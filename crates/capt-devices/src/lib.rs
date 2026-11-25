//! Which CAPT printers this project knows about.
//!
//! Both the Windows capsule and the Android core read this one table, so a
//! printer is recognised the same way everywhere. Adding a model is one row;
//! if it compresses pages differently, it also needs its own encoder.
//!
//! CAPT printers come in two families and they are not interchangeable:
//!
//! * [`Protocol::Scoa`] — CAPT 1 with SCoA compression. LBP-800/810/1120/1210/
//!   3200. This is what the capsule encodes today.
//! * [`Protocol::HiScoa`] — later CAPT with Hi-SCoA compression. LBP-2900 and
//!   almost everything after it: 3000, 3010, 3050, 3150, 6000, 6018. The
//!   page stream is different, so SCoA code cannot print on these.
//!
//! `tested` is deliberately separate from the protocol: a model can share the
//! encoder and still have different margins, status bits or feeder behaviour.
//! Only a model that has actually put a sheet through is marked tested.

#![forbid(unsafe_code)]

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Protocol {
    /// CAPT 1, SCoA compression.
    Scoa,
    /// CAPT with Hi-SCoA compression.
    HiScoa,
}

impl Protocol {
    pub fn label(self) -> &'static str {
        match self {
            Protocol::Scoa => "SCoA",
            Protocol::HiScoa => "Hi-SCoA",
        }
    }

    /// Whether this build carries an encoder for the family.
    pub fn implemented(self) -> bool {
        matches!(self, Protocol::Scoa)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Device {
    /// USB vendor and product id, when it is known for certain.
    pub usb: Option<(u16, u16)>,
    /// Fragment of the Windows device instance, lower case, dashes optional:
    /// `canonlbp-810` also matches `CANONLBP810AC2D`.
    pub instance: &'static str,
    pub name: &'static str,
    pub protocol: Protocol,
    /// Native raster resolution, dots per inch.
    pub dpi: u32,
    /// A sheet of this model has actually come out of this project.
    pub tested: bool,
}

impl Device {
    /// Can the capsule send a page to this model right now?
    pub fn ready(&self) -> bool {
        self.protocol.implemented() && self.tested
    }
}

/// The models worth knowing about. PIDs are from the USB ID lists and from
/// reports on real hardware; anything uncertain is marked in a comment.
pub const DEVICES: &[Device] = &[
    Device {
        usb: Some((0x04a9, 0x260a)),
        instance: "canonlbp-810",
        name: "Canon LBP-810",
        protocol: Protocol::Scoa,
        dpi: 600,
        tested: true,
    },
    Device {
        // Same SCoA encoder as the 810, different geometry: not verified yet.
        usb: Some((0x04a9, 0x262b)),
        instance: "canonlbp-1120",
        name: "Canon LBP-1120",
        protocol: Protocol::Scoa,
        dpi: 600,
        tested: false,
    },
    Device {
        // Same SCoA encoder, page window differs from the 810.
        usb: None,
        instance: "canonlbp-3200",
        name: "Canon LBP-3200",
        protocol: Protocol::Scoa,
        dpi: 600,
        tested: false,
    },
    Device {
        usb: Some((0x04a9, 0x2676)),
        instance: "canonlbp-2900",
        name: "Canon LBP-2900",
        protocol: Protocol::HiScoa,
        dpi: 600,
        tested: false,
    },
    Device {
        // PID from an Astra install note, not seen on the cable yet.
        usb: Some((0x04a9, 0x2771)),
        instance: "canonlbp-3000",
        name: "Canon LBP-3000",
        protocol: Protocol::HiScoa,
        dpi: 600,
        tested: false,
    },
];

/// Letters, digits and `&` only: so `VID_04A9&PID_260A` and
/// `CANONLBP-810AC2D` match whatever separators Windows put between them.
fn squash(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '&')
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// The model behind a Windows device path or instance id, if it is one of ours.
pub fn from_instance_id(text: &str) -> Option<&'static Device> {
    let key = squash(text);
    DEVICES.iter().find(|device| {
        if let Some((vid, pid)) = device.usb {
            let id = format!("vid{vid:04x}&pid{pid:04x}");
            if key.contains(&id) {
                return true;
            }
        }
        key.contains(&squash(device.instance))
    })
}

/// The model this build prints on when nothing more specific is chosen.
pub fn ready_default() -> Option<&'static Device> {
    DEVICES.iter().find(|device| device.ready())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_the_810_by_usb_id() {
        let path = r"\\?\usb#vid_04a9&pid_260a#6&1a2b3c4d&0&1#{4d36e979-e325-11ce-bfc1-08002be10318}";
        let device = from_instance_id(path).expect("810");
        assert_eq!(device.name, "Canon LBP-810");
        assert_eq!(device.protocol, Protocol::Scoa);
        assert!(device.ready());
    }

    #[test]
    fn recognises_the_810_by_windows_instance_name() {
        let device = from_instance_id(r"USBPRINT\CANONLBP-810AC2D\6&1a2b3c4d&0&USB001")
            .expect("810 by name");
        assert!(device.ready());
    }

    #[test]
    fn recognises_hi_scoa_models_and_does_not_claim_they_print() {
        let device = from_instance_id(r"\\?\usb#vid_04a9&pid_2676#0#{4d36e979}")
            .expect("2900");
        assert_eq!(device.name, "Canon LBP-2900");
        assert_eq!(device.protocol, Protocol::HiScoa);
        assert!(!device.ready());
    }

    #[test]
    fn unknown_devices_stay_unknown() {
        assert!(from_instance_id(r"USB\VID_046D&PID_C52B").is_none());
    }

    #[test]
    fn the_default_is_the_model_that_works() {
        assert_eq!(ready_default().map(|d| d.name), Some("Canon LBP-810"));
    }
}
