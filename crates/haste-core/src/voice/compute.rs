use super::model::{self, ModelKey};
use crate::error::{Error, Result};
use crate::storage::Settings;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex};
use std::thread;
use transcribe_cpp::{Backend, DeviceType, Model, ModelOptions};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Request {
    Auto,
    Cpu,
    Gpu,
}

impl Request {
    fn parse(value: &str) -> Result<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "cpu" => Ok(Self::Cpu),
            "gpu" if cfg!(any(feature = "vulkan", target_os = "macos")) => Ok(Self::Gpu),
            "gpu" => Err(Error::with_fix(
                "This build does not support GPU speech recognition",
                "choose Auto or CPU, or install a Vulkan-enabled build",
            )),
            _ => Err(Error::with_fix(
                "Unknown speech device",
                "choose Auto, CPU or GPU in Settings",
            )),
        }
    }
}

pub(super) struct Decoder {
    request: Request,
    key: ModelKey,
    pub model: Model,
    pub threads: i32,
}

// Check the local model and settings before requesting microphone access, but
// don't put native loading or an in-progress preload on the path to first PCM.
pub(super) struct Plan {
    request: Request,
    key: ModelKey,
    file: std::fs::File,
    pub avoid_bluetooth: bool,
    pub isolate: bool,
}

impl Plan {
    pub fn resolve(path: Option<PathBuf>) -> Result<Self> {
        let settings = Settings::load();
        let request = Request::parse(&settings.speech_device)?;
        let (key, file) = model::resolve(path)?;
        Ok(Self {
            request,
            key,
            file,
            avoid_bluetooth: settings.avoid_bluetooth,
            isolate: settings.voice_isolation,
        })
    }
}

#[derive(Clone, Default)]
pub(super) struct Cache(Arc<Mutex<Option<Arc<Decoder>>>>);

impl Cache {
    pub fn is_warm(&self) -> bool {
        self.0.try_lock().is_ok_and(|slot| slot.is_some())
    }

    pub fn warm_up(&self, path: Option<PathBuf>) -> Result<()> {
        let plan = Plan::resolve(path)?;
        if plan.isolate {
            super::isolation::warm_up()?;
        }
        let mut slot = self.lock()?;
        // A real press can overtake a background model check.
        if !slot.as_ref().is_some_and(|d| Arc::strong_count(d) > 1) {
            Self::ensure(&mut slot, plan)?;
        }
        Ok(())
    }

    pub fn acquire(&self, plan: Plan) -> Result<Arc<Decoder>> {
        let mut slot = self.lock()?;
        if slot.as_ref().is_some_and(|d| Arc::strong_count(d) > 1) {
            return Err(Error::new("previous speech session is still closing"));
        }
        Self::ensure(&mut slot, plan).cloned()
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, Option<Arc<Decoder>>>> {
        self.0
            .lock()
            .map_err(|_| Error::new("speech model loader panicked"))
    }

    fn ensure(slot: &mut Option<Arc<Decoder>>, plan: Plan) -> Result<&Arc<Decoder>> {
        // Keep the verified file open through native load. Drop old weights
        // before allocating new ones, under the same lock as lease acquisition.
        let Plan {
            request,
            key,
            file: _file,
            ..
        } = plan;
        if slot.as_ref().is_none_or(|d| d.request != request || d.key != key) {
            *slot = None;
            return Ok(slot.insert(Arc::new(load(key, request)?)));
        }
        Ok(slot.as_ref().unwrap())
    }

    #[cfg(test)]
    pub fn resident(&self) -> std::sync::Weak<Decoder> {
        Arc::downgrade(self.0.lock().unwrap().as_ref().unwrap())
    }
}

fn thread_budget(available: usize, gpu: bool) -> i32 {
    // Keep at least half the logical CPUs available to the desktop, capture and
    // other tasks. The GPU path needs only a small host-side worker pool.
    (available / 2).clamp(1, if gpu { 2 } else { 6 }) as i32
}

fn fits_gpu(model_bytes: u64, free: u64, total: u64) -> bool {
    // Leave space for decoder scratch buffers and the compositor. A zero
    // counter means the driver doesn't report it, not that the GPU is full.
    let required = model_bytes.saturating_add(512 * 1024 * 1024);
    (total == 0 || total >= required) && (free == 0 || free >= required)
}

fn load(key: ModelKey, request: Request) -> Result<Decoder> {
    let path = &key.path;
    static INIT: LazyLock<Result<()>> = LazyLock::new(|| {
        transcribe_cpp::init_logging();
        transcribe_cpp::init_backends_default()
            .map_err(|e| Error::new(format!("could not initialize speech backends: {e}")))
    });
    INIT.as_ref().map_err(Clone::clone)?;
    let cpus = thread::available_parallelism().map_or(1, |n| n.get());
    if request != Request::Cpu && cfg!(any(feature = "vulkan", target_os = "macos")) {
        let device = transcribe_cpp::devices()
            .into_iter()
            .filter(|d| matches!(d.device_type, DeviceType::Gpu | DeviceType::Igpu))
            .filter(|d| fits_gpu(key.bytes(), d.memory_free, d.memory_total))
            .max_by_key(|d| {
                (
                    d.device_type == DeviceType::Gpu,
                    d.memory_free,
                    d.memory_total,
                )
            });
        if let Some(device) = device {
            // An exact device request cannot silently bind the weights to CPU.
            let options = ModelOptions {
                device: Some(device),
                ..Default::default()
            };
            match Model::load_with(path, &options) {
                Ok(model) => {
                    return Ok(Decoder {
                        request,
                        key,
                        model,
                        threads: thread_budget(cpus, true),
                    })
                }
                Err(
                    transcribe_cpp::Error::Backend(_)
                    | transcribe_cpp::Error::Unsupported(_)
                    | transcribe_cpp::Error::OutOfMemory(_),
                ) if request == Request::Auto => (),
                Err(e) => {
                    return Err(Error::with_fix(
                        format!("could not load Haste Voice on GPU: {e}"),
                        "check the model and GPU driver or choose CPU in Settings",
                    ))
                }
            }
        } else if request == Request::Gpu {
            return Err(Error::with_fix(
                "No supported GPU with enough memory for Haste Voice",
                "free GPU memory, check the graphics driver, or choose Auto or CPU in Settings",
            ));
        }
    }
    let options = ModelOptions {
        backend: Backend::Cpu,
        ..Default::default()
    };
    let model = Model::load_with(path, &options).map_err(|e| {
        Error::with_fix(
            format!("could not load Haste Voice on CPU: {e}"),
            "check available memory and the model installed by `haste model download`",
        )
    })?;
    Ok(Decoder {
        request,
        key,
        model,
        threads: thread_budget(cpus, false),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_acceleration_never_silently_becomes_auto() {
        assert_eq!(
            Request::parse("GPU").is_ok(),
            cfg!(any(feature = "vulkan", target_os = "macos"))
        );
        assert!(Request::parse("npu").is_err());
        assert_eq!(Request::parse("CPU").unwrap(), Request::Cpu);
    }

    #[test]
    fn limited_resources_do_not_trigger_all_core_or_oversized_gpu_loads() {
        assert_eq!(thread_budget(1, false), 1);
        assert_eq!(thread_budget(4, false), 2);
        assert!(thread_budget(128, true) < thread_budget(128, false));
        assert!(thread_budget(128, false) <= 6);
        let gib = 1024 * 1024 * 1024;
        assert!(!fits_gpu(gib, gib, 4 * gib));
        assert!(!fits_gpu(gib, 0, gib));
        assert!(fits_gpu(gib, 2 * gib, 4 * gib));
    }
}
