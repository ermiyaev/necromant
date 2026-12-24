//! Which CAPT printers this project knows about.
//!
//! Both the Windows capsule and the Android core read this one table, so a
//! printer is recognised the same way everywhere. Adding a model is one row;
//! if it compresses pages differently, it also needs its own encoder.
//!
//! CAPT printers come in two families and they are not interchangeable:
//!
//! * [`Protocol::Scoa`] — CAPT 1.0 with SCoA compression. LBP-800/810/1120/
//!   1210/3200. This is what the capsule encodes today. Canon shipped 32-bit
//!   drivers for these (LBP-810: CAPT R110; LBP-1120/1210: R1.10), and never
//!   released 64-bit ones, so on modern 64-bit Windows they cannot print at
//!   all — a compatibility mode only changes the installer, not the driver
//!   architecture. These are the printers this project exists for.
//! * [`Protocol::HiScoa`] — later CAPT with Hi-SCoA compression. LBP-2900,
//!   3000 and almost everything after. Canon shipped 64-bit drivers for them
//!   up to Windows 10, so they are not the revival target, and their page
//!   stream is different: SCoA code cannot print on them.
//!
//! `tested` is deliberately separate from the protocol: a model can share the
//! encoder and still have different margins, status bits or feeder behaviour.
//! Only a model that has actually put a sheet through is marked tested; the
//! flag is informational and does not block printing on the same SCoA encoder.
//! Printing on an untested model is allowed at the user's own risk.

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
    /// Informational only: untested models with an implemented encoder are
    /// still allowed to print at the user's own risk.
    pub tested: bool,
}

impl Device {
    /// Can the capsule send a page to this model right now?
    /// Any model whose page encoder exists may print; testing status is shown
    /// in the UI and documentation, not used as a hard block.
    pub fn ready(&self) -> bool {
        self.protocol.implemented()
    }
}

/// The models worth knowing about. PIDs are from the USB ID lists and from
/// reports on real hardware; anything uncertain is marked in a comment.
pub const DEVICES: &[Device] = &[
    Device {
        // Not in the USB ID lists; recognised by the Windows instance name.
        usb: None,
        instance: "canonlbp-800",
        name: "Canon LBP-800",
        protocol: Protocol::Scoa,
        dpi: 600,
        tested: false,
    },
    Device {
        usb: Some((0x04a9, 0x260a)),
        instance: "canonlbp-810",
        name: "Canon LBP-810",
        protocol: Protocol::Scoa,
        dpi: 600,
        tested: true,
    },
    Device {
        usb: Some((0x04a9, 0x262b)),
        instance: "canonlbp-1120",
        name: "Canon LBP-1120",
        protocol: Protocol::Scoa,
        dpi: 600,
        tested: false,
    },
    Device {
        usb: Some((0x04a9, 0x2617)),
        instance: "canonlbp-1210",
        name: "Canon LBP-1210",
        protocol: Protocol::Scoa,
        dpi: 600,
        tested: false,
    },
    Device {
        usb: Some((0x04a9, 0x2636)),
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
        usb: Some((0x04a9, 0x266a)),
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
/// Prefer a model that has actually been tested with this project.
pub fn ready_default() -> Option<&'static Device> {
    DEVICES
        .iter()
        .find(|device| device.ready() && device.tested)
        .or_else(|| DEVICES.iter().find(|device| device.ready()))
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
    fn the_whole_scoa_family_is_ready_but_untested_models_are_marked() {
        // LBP-1120, LBP-1210, LBP-3200: same encoder as the 810. They are
        // allowed to print; only the "tested on paper" flag stays false.
        for (pid, name) in [
            (0x262b, "Canon LBP-1120"),
            (0x2617, "Canon LBP-1210"),
            (0x2636, "Canon LBP-3200"),
        ] {
            let path = format!(r"\\?\usb#vid_04a9&pid_{pid:04x}#0#{{4d36e979}}");
            let device = from_instance_id(&path).expect(name);
            assert_eq!(device.name, name);
            assert_eq!(device.protocol, Protocol::Scoa);
            assert!(device.ready(), "{name} shares the SCoA encoder and must print");
            assert!(!device.tested, "{name} has not been tested on paper yet");
        }
    }

    #[test]
    fn the_3000_is_266a_and_speaks_hi_scoa() {
        let device = from_instance_id(r"\\?\usb#vid_04a9&pid_266a#0").expect("3000");
        assert_eq!(device.name, "Canon LBP-3000");
        assert_eq!(device.protocol, Protocol::HiScoa);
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
