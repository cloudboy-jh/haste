//! Resolve a concrete endpoint before querying its format or opening a stream.
//! CPAL's WASAPI default handle follows Windows route changes, even mid-hold.

use crate::error::{Error, Result};
use cpal::traits::{DeviceTrait, HostTrait};
use cpal::{Device, DeviceDescription, DeviceId, DeviceType, Host, InterfaceType};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
enum Transport {
    Wired,
    #[cfg(any(not(target_os = "macos"), test))]
    Unknown,
    Bluetooth,
}

fn bluetooth_hint(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    [
        "bluetooth",
        "hands-free",
        "hands free",
        "handsfree",
        "hands‑free",
        "airpods",
        "hands_free",
        "hands–free",
        "bthhf",
        "bthle",
        "bthenum",
        "bluez",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
        || lower
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|part| matches!(part, "hfp" | "hsp" | "bt" | "a2dp" | "sco"))
}

#[cfg(any(windows, test))]
fn bus(instance: &str) -> Transport {
    let enumerator = instance.split('\\').next().unwrap_or_default();
    match enumerator.to_ascii_uppercase().as_str() {
        name if name.starts_with("BTH") || name.starts_with("BLUETOOTH") => Transport::Bluetooth,
        "USB" | "HDAUDIO" | "INTELAUDIO" => Transport::Wired,
        _ => Transport::Unknown,
    }
}

// An endpoint's friendly name can be changed, and its own enumerator is often
// just MMDEVAPI. Inspect the backing PnP nodes without activating an audio client.
#[cfg(windows)]
fn physical_transport(endpoint: &str) -> Transport {
    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
        CM_Get_Device_IDW, CM_Get_Parent, CM_Locate_DevNodeW, CM_LOCATE_DEVNODE_NORMAL, CR_SUCCESS,
        MAX_DEVICE_ID_LEN,
    };
    let instance: Vec<u16> = format!(r"SWD\MMDEVAPI\{endpoint}")
        .encode_utf16()
        .chain([0])
        .collect();
    let mut node = 0;
    // SAFETY: the instance is NUL-terminated; all output pointers refer to
    // writable locals and the ID buffer length is supplied in UTF-16 units.
    unsafe {
        if CM_Locate_DevNodeW(&mut node, instance.as_ptr(), CM_LOCATE_DEVNODE_NORMAL) != CR_SUCCESS
        {
            return Transport::Unknown;
        }
        for _ in 0..8 {
            let mut parent = 0;
            let mut id = [0u16; MAX_DEVICE_ID_LEN as usize];
            if CM_Get_Parent(&mut parent, node, 0) != CR_SUCCESS
                || CM_Get_Device_IDW(parent, id.as_mut_ptr(), MAX_DEVICE_ID_LEN, 0) != CR_SUCCESS
            {
                break;
            }
            let len = id.iter().position(|&c| c == 0).unwrap_or(id.len());
            let transport = bus(&String::from_utf16_lossy(&id[..len]));
            if transport != Transport::Unknown {
                return transport;
            }
            node = parent;
        }
    }
    Transport::Unknown
}

fn transport(id: &DeviceId, desc: &DeviceDescription) -> Transport {
    let interface = desc.interface_type();
    if interface == InterfaceType::Bluetooth
        || [
            Some(desc.name()),
            desc.driver(),
            desc.manufacturer(),
            desc.address(),
            Some(id.id()),
        ]
        .into_iter()
        .flatten()
        .chain(desc.extended())
        .any(bluetooth_hint)
    {
        return Transport::Bluetooth;
    }
    #[cfg(windows)]
    match physical_transport(id.id()) {
        Transport::Unknown => (),
        known => return known,
    }
    #[cfg(target_os = "macos")]
    {
        // CoreAudio does not expose transport to CPAL. Names are the available
        // evidence; a non-Bluetooth name is treated as wired so built-in
        // microphones remain selectable with Bluetooth avoidance on.
        Transport::Wired
    }
    #[cfg(not(target_os = "macos"))]
    match interface {
        InterfaceType::BuiltIn
        | InterfaceType::Usb
        | InterfaceType::Pci
        | InterfaceType::Line
        | InterfaceType::Thunderbolt
        | InterfaceType::FireWire
        | InterfaceType::Spdif => Transport::Wired,
        _ => Transport::Unknown,
    }
}

struct Input<T> {
    name: String,
    id: DeviceId,
    transport: Transport,
    kind: DeviceType,
    device: T,
}

impl<T> Input<T> {
    fn wired_microphone(&self) -> bool {
        // Stereo Mix, line-in and digital passthrough can live on the very
        // same hardware as a microphone. Don't automatically pick those.
        if self.transport != Transport::Wired {
            return false;
        }
        if matches!(
            self.kind,
            DeviceType::Microphone | DeviceType::Headset | DeviceType::Handset
        ) {
            return true;
        }
        #[cfg(target_os = "macos")]
        {
            let name = self.name.to_ascii_lowercase();
            name.contains("microphone") || name.contains("built-in") || name.contains("built in")
        }
        #[cfg(not(target_os = "macos"))]
        false
    }
}

fn inputs(host: &Host) -> Result<Vec<Input<Device>>> {
    let devices = host
        .input_devices()
        .map_err(|e| Error::new(format!("could not list microphones: {e}")))?;
    Ok(devices
        .filter_map(|device| {
            let id = device.id().ok()?;
            let desc = device.description().ok()?;
            if desc.name().trim().is_empty() {
                return None;
            }
            Some(Input {
                name: desc.name().to_owned(),
                transport: transport(&id, &desc),
                kind: desc.device_type(),
                id,
                device,
            })
        })
        .collect())
}

pub(super) fn names() -> Vec<String> {
    let mut inputs = inputs(&cpal::default_host()).unwrap_or_default();
    inputs.sort_by_key(|input| input.transport);
    let mut names: Vec<String> = Vec::with_capacity(inputs.len());
    for input in inputs {
        if !names.iter().any(|n| n.eq_ignore_ascii_case(&input.name)) {
            names.push(input.name);
        }
    }
    names
}

pub(super) fn open_target(
    preferred: Option<&str>,
    avoid_bluetooth: bool,
) -> Result<(Device, String)> {
    let host = cpal::default_host();
    let mut devices = inputs(&host)?;
    // Resolve afresh for each hold or preview. Never pass CPAL's roaming
    // default handle to the stream, even when avoidance is switched off.
    let default = if preferred.is_none() {
        host.default_input_device()
            .and_then(|device| device.id().ok())
    } else {
        None
    };
    let index = select(&devices, preferred, default.as_ref(), avoid_bluetooth)?;
    let input = devices.swap_remove(index);
    Ok((input.device, input.name))
}

fn select<T>(
    inputs: &[Input<T>],
    preferred: Option<&str>,
    default: Option<&DeviceId>,
    avoid_bluetooth: bool,
) -> Result<usize> {
    let mut matches = inputs
        .iter()
        .enumerate()
        .filter(|(_, input)| match preferred {
            Some(name) => input.name.eq_ignore_ascii_case(name),
            None => Some(&input.id) == default,
        });
    let selected = matches.next();
    if matches.next().is_some() {
        return Err(Error::with_fix(
            "Multiple microphones match the selection",
            "rename the inputs in the system settings or choose a unique microphone in Settings",
        ));
    }
    let unique = |candidate: &Input<T>| {
        inputs
            .iter()
            .filter(|input| input.name.eq_ignore_ascii_case(&candidate.name))
            .count()
            == 1
    };
    if preferred.is_none()
        && avoid_bluetooth
        && selected.is_none_or(|(_, input)| input.transport != Transport::Wired)
    {
        let mut wired = inputs
            .iter()
            .enumerate()
            .filter(|(_, input)| input.wired_microphone());
        if let (Some((index, candidate)), None) = (wired.next(), wired.next()) {
            if unique(candidate) {
                return Ok(index);
            }
        }
    }
    let Some((index, input)) = selected else {
        return Err(Error::with_fix(
            match preferred {
                Some(name) => format!("Microphone “{name}” is unavailable"),
                None => "No default microphone is available".to_string(),
            },
            "reconnect it or choose another microphone in Settings",
        ));
    };
    if avoid_bluetooth && input.transport != Transport::Wired {
        let reason = match input.transport {
            Transport::Bluetooth => "Bluetooth capture can interrupt stereo playback",
            _ => "could not verify a non-Bluetooth connection",
        };
        let alternative = inputs
            .iter()
            .find(|other| other.wired_microphone() && unique(other));
        let fix = match alternative {
            Some(other) => format!(
                "select “{}” in Settings, or turn off Bluetooth avoidance to use “{}”",
                other.name, input.name
            ),
            None => "connect and select a built-in or wired microphone, or explicitly turn off Bluetooth avoidance in Settings".to_owned(),
        };
        return Err(Error::with_fix(
            format!("Microphone “{}” disabled: {reason}", input.name),
            fix,
        ));
    }
    Ok(index)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn endpoint(id: &str, name: &str, transport: Transport) -> Input<()> {
        Input {
            name: name.to_owned(),
            id: DeviceId::new(cpal::ALL_HOSTS[0], id),
            transport,
            kind: DeviceType::Microphone,
            device: (),
        }
    }

    #[test]
    fn renamed_and_hands_free_endpoints_are_detected() {
        for name in [
            "Hands-Free AG Audio",
            "Headphones (BT)",
            "my AirPods",
            "mic_hfp",
            "Hands‑Free",
        ] {
            assert!(bluetooth_hint(name));
        }
        assert!(!bluetooth_hint("USB headset microphone"));
        assert_eq!(bus(r"BTHHFENUM\BthHFPAudio\1"), Transport::Bluetooth);
        assert_eq!(bus(r"BTHLEDEVICE\7"), Transport::Bluetooth);
        assert_eq!(bus(r"SWD\MMDEVAPI\5"), Transport::Unknown);
        assert_eq!(bus(r"USB\VID_1234"), Transport::Wired);
    }

    #[test]
    fn only_an_unambiguous_wired_device_can_replace_the_bluetooth_default() {
        let devices = [
            endpoint("1", "Calls", Transport::Bluetooth),
            endpoint("2", "Desk", Transport::Wired),
        ];
        let default = Some(&devices[0].id);
        assert_eq!(select(&devices, None, default, true).unwrap(), 1);
        let several = [
            endpoint("1", "Calls", Transport::Bluetooth),
            endpoint("2", "Desk", Transport::Wired),
            endpoint("3", "USB", Transport::Wired),
        ];
        assert!(select(&several, None, default, true).is_err());
        assert!(select(&devices, Some("Calls"), default, true).is_err());
        assert_eq!(select(&devices, Some("Calls"), None, false).unwrap(), 0);
        assert!(select(&devices, Some("unplugged"), default, true).is_err());
        assert_eq!(select(&devices, Some("desk"), default, true).unwrap(), 1);
        assert_eq!(select(&devices, None, default, false).unwrap(), 0);
        assert!(select(&devices, Some("unplugged"), default, false).is_err());
        assert!(select(&devices, None, None, false).is_err());
    }

    #[test]
    fn changing_default_resolves_again_without_guessing_or_selecting_a_loopback() {
        let devices = [
            endpoint("1", "Wireless", Transport::Unknown),
            endpoint("2", "Desk", Transport::Wired),
            Input {
                kind: DeviceType::Unknown,
                ..endpoint("3", "Stereo Mix", Transport::Wired)
            },
        ];
        let gone = endpoint("4", "Disconnected", Transport::Wired);
        for default in [None, Some(&gone.id), Some(&devices[0].id)] {
            assert_eq!(select(&devices, None, default, true).unwrap(), 1);
        }
        assert!(select(&devices[2..], None, None, true).is_err());
        assert!(select(&devices, None, Some(&gone.id), false).is_err());
        assert!(select(&devices, Some("Wireless"), None, true).is_err());
        assert_eq!(
            select(&devices, None, Some(&devices[0].id), false).unwrap(),
            0
        );
        assert_eq!(
            select(&devices, None, Some(&devices[1].id), false).unwrap(),
            1
        );
    }

    #[test]
    fn ambiguous_names_and_unverified_routes_fail_closed() {
        let devices = [
            endpoint("a", "Mic", Transport::Unknown),
            endpoint("b", "MIC", Transport::Wired),
        ];
        assert!(select(&devices, Some("Mic"), None, false).is_err());
        assert!(select(&devices, None, Some(&devices[0].id), true).is_err());
        assert_eq!(
            select(&devices, None, Some(&devices[1].id), true).unwrap(),
            1
        );
    }
}
