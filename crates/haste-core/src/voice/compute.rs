use crate::error::{Error, Result};
use crate::storage::Settings;
use std::path::{Path, PathBuf};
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
    pub model: Model,
    pub threads: i32,
}

#[derive(Default)]
pub(super) struct Cache(Arc<Mutex<Option<Arc<Decoder>>>>);

impl Cache {
    pub async fn prepare(&self, path: PathBuf) -> Result<(Arc<Decoder>, bool)> {
        let cache = self.0.clone();
        tokio::task::spawn_blocking(move || {
            let settings = Settings::load();
            let request = Request::parse(&settings.speech_device)?;
            // Hold through native load/drop even if a caller abandons its start
            // future. Never have two copies of the model resident on a mode change.
            let mut slot = cache
                .lock()
                .map_err(|_| Error::new("speech model loader panicked"))?;
            if let Some(decoder) = slot.as_ref() {
                if Arc::strong_count(decoder) > 1 {
                    return Err(Error::new("previous speech session is still closing"));
                }
                if decoder.request == request {
                    return Ok((decoder.clone(), settings.avoid_bluetooth));
                }
                *slot = None;
            }
            let decoder = Arc::new(load(&path, request)?);
            *slot = Some(decoder.clone());
            Ok((decoder, settings.avoid_bluetooth))
        })
        .await
        .map_err(|e| Error::new(format!("speech model loader failed: {e}")))?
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

fn load(path: &Path, request: Request) -> Result<Decoder> {
    let metadata = path.metadata().ok().filter(|m| m.is_file()).ok_or_else(|| Error::with_fix(
        format!("speech model not found at {}", path.display()),
        "run `haste model download` or open Settings → General to download Parakeet Unified English",
    ))?;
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
            .filter(|d| fits_gpu(metadata.len(), d.memory_free, d.memory_total))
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
                        format!("could not load Parakeet on GPU: {e}"),
                        "check the model and GPU driver or choose CPU in Settings",
                    ))
                }
            }
        } else if request == Request::Gpu {
            return Err(Error::with_fix(
                "No supported GPU with enough memory for Parakeet",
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
            format!("could not load Parakeet on CPU: {e}"),
            "check available memory and the model installed by `haste model download`",
        )
    })?;
    Ok(Decoder {
        request,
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
