use super::{any_active, Activity};
use crate::context::process_name_for_pid;
use windows::core::Interface;
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::{RPC_E_CHANGED_MODE, S_OK};
use windows::Win32::Media::Audio::{
    eCapture, eRender, AudioSessionStateActive, EDataFlow, IAudioSessionControl2,
    IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PropVariantToString};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, CLSCTX_INPROC_SERVER,
    COINIT_MULTITHREADED, STGM_READ,
};

struct Apartment;

impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

pub(super) fn active(query: Activity) -> Option<bool> {
    let flow = match query {
        Activity::OtherCapture => eCapture,
        Activity::Playback(_) => eRender,
    };
    visit(flow, |_| (), |pid| query.matches(pid))
}

// Only activate the session manager. In particular, don't open an IAudioClient
// to discover device formats: that can switch a headset's Bluetooth profile.
fn visit(
    flow: EDataFlow,
    mut device: impl FnMut(&IMMDevice),
    mut matches: impl FnMut(u32) -> bool,
) -> Option<bool> {
    // SAFETY: all interfaces stay on this thread, dropping before the apartment.
    // A caller already in an STA owns its own initialization; no notifications
    // or callbacks are registered here.
    unsafe {
        let init = CoInitializeEx(None, COINIT_MULTITHREADED);
        let _apartment = if init == RPC_E_CHANGED_MODE {
            None
        } else {
            init.ok().ok()?;
            Some(Apartment)
        };
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_INPROC_SERVER).ok()?;
        let endpoints = enumerator
            .EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE)
            .ok()?;
        let count = endpoints.GetCount().ok()?;
        any_active((0..count).map(|index| {
            let endpoint = endpoints.Item(index).ok()?;
            device(&endpoint);
            let manager: IAudioSessionManager2 = endpoint.Activate(CLSCTX_ALL, None).ok()?;
            let sessions = manager.GetSessionEnumerator().ok()?;
            let count = sessions.GetCount().ok()?;
            any_active((0..count).map(|index| {
                let session = sessions.GetSession(index).ok()?;
                if session.GetState().ok()? != AudioSessionStateActive {
                    return Some(false);
                }
                let control: IAudioSessionControl2 = session.cast().ok()?;
                // The projected GetProcessId loses AUDCLNT_S_NO_SINGLE_PROCESS.
                // For shared sessions the reported creator cannot exclude other PIDs.
                let mut pid = 0;
                let status = (control.vtable().GetProcessId)(control.as_raw(), &mut pid);
                status.ok().ok()?;
                if pid == 0 {
                    return (control.IsSystemSoundsSession() == S_OK).then_some(false);
                }
                if matches(pid) {
                    Some(true)
                } else {
                    (status == S_OK).then_some(false)
                }
            }))
        }))
    }
}

fn endpoint_name(endpoint: &IMMDevice) -> Option<String> {
    let mut buffer = [0u16; 512];
    // SAFETY: the store is read-only. Clear its owned value even on conversion failure.
    unsafe {
        let store = endpoint.OpenPropertyStore(STGM_READ).ok()?;
        let mut value = store.GetValue(&PKEY_Device_FriendlyName).ok()?;
        let converted = PropVariantToString(&value, &mut buffer);
        let _ = PropVariantClear(&mut value);
        converted.ok()?;
    }
    super::inventory::label(&buffer)
}

pub(super) fn append_profile(rows: &mut Vec<(String, String)>) {
    for (flow, hardware, activity) in [
        (eCapture, "Microphones", "Using microphone"),
        (eRender, "Audio outputs", "Playing audio"),
    ] {
        let mut devices = Vec::new();
        let mut apps = Vec::new();
        let complete = visit(
            flow,
            |endpoint| {
                devices.push(endpoint_name(endpoint).unwrap_or_else(|| "Unnamed device".into()));
            },
            |pid| {
                if pid != std::process::id() {
                    let name = process_name_for_pid(pid).unwrap_or_else(|| "Unknown app".into());
                    if !apps.contains(&name) {
                        apps.push(name);
                    }
                }
                false // Collect every session, not just the first match.
            },
        )
        .is_some();
        for (key, mut names) in [(hardware, devices), (activity, apps)] {
            names.sort_unstable();
            let value = if names.is_empty() {
                if complete { "None" } else { "Unavailable" }.into()
            } else {
                names.join(" · ")
            };
            rows.push((key.into(), value));
        }
    }
}
