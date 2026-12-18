//! The public part of the driver's fault report: fixed words, flags and
//! bounded counts, nothing the driver wrote. Its addresses and texts go to
//! the private file only (recorder.rs).

/// What became of the driver's fault report.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum FaultStatus {
    /// The driver does not offer `VK_EXT_device_fault`.
    #[default]
    Unsupported,
    /// Offered, not asked for (`AURORA_GPU_DEVICE_FAULT=0`, or a device
    /// that did not open with it).
    Disabled,
    /// Lost, the report not read yet (the reader thread has not finished).
    Pending,
    /// Read: the driver gave no address, no record and no text.
    NoDetail,
    /// The driver's query failed.
    Failed,
    /// Read, cut to the limits ([`MAX_ADDRESSES`], [`MAX_VENDORS`]).
    Truncated,
    /// Read.
    Collected,
    /// Not read: the loss was simulated (`AURORA_DEMO_GPU_LOST`,
    /// `AURORA_GPU_START_FAIL=lost`).
    Simulated,
    /// Not read: wgpu called the device lost, Vulkan did not.
    Unconfirmed,
    /// Asked for; no loss.
    NotRequested,
    /// Asked for, but nothing to read it with after a loss: its fence was
    /// not made at device open (out of memory, vulkan.rs `Native::new`).
    Unreadable,
}

/// The fault statuses in the order of their numbers on disk.
const STATUSES: [FaultStatus; 11] = [
    FaultStatus::Unsupported,
    FaultStatus::Disabled,
    FaultStatus::Pending,
    FaultStatus::NoDetail,
    FaultStatus::Failed,
    FaultStatus::Truncated,
    FaultStatus::Collected,
    FaultStatus::Simulated,
    FaultStatus::Unconfirmed,
    FaultStatus::NotRequested,
    FaultStatus::Unreadable,
];

/// The addresses and vendor records read at most: the driver's counts are
/// not trusted for the size of the arrays.
pub(super) const MAX_ADDRESSES: u32 = 1024;
pub(super) const MAX_VENDORS: u32 = 256;

/// The kinds of the faulting addresses, by bit of [`Report::address_kinds`].
const ADDRESS_KINDS: [&str; 5] = ["read-invalid", "write-invalid", "execute-invalid", "instruction pointer", "other"];

/// The driver's fault report as the crash report may publish it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// The driver offers the extension and its `deviceFault` feature.
    pub(super) offered: bool,
    /// The device was opened with it.
    pub(super) enabled: bool,
    pub(super) fault: FaultStatus,
    /// Faulting addresses read (their values stay private).
    pub(super) addresses: u32,
    /// Vendor records read (their codes and texts stay private).
    pub(super) vendors: u32,
    /// The kinds of those addresses, one bit each of [`ADDRESS_KINDS`].
    pub(super) address_kinds: u32,
    /// The device was lost, whatever became of the report: a device that
    /// did not ask for it keeps its status (not offered, not asked for)
    /// and still shows its row in the crash report.
    pub(super) lost: bool,
}

impl Report {
    /// The report before any loss, for a device opened with `enabled` on a
    /// driver that `offered` it.
    pub(super) fn at_start(offered: bool, enabled: bool) -> Self {
        Self {
            offered,
            enabled,
            fault: if enabled {
                FaultStatus::NotRequested
            } else if offered {
                FaultStatus::Disabled
            } else {
                FaultStatus::Unsupported
            },
            ..Self::default()
        }
    }

    /// The report of a device opened with it that has nothing to read it
    /// with ([`FaultStatus::Unreadable`]).
    pub(super) fn unreadable(mut self) -> Self {
        if self.enabled {
            self.fault = FaultStatus::Unreadable;
        }
        self
    }

    /// The status before the report is read, for a loss Vulkan may have
    /// `confirmed` (a simulated one is not).
    pub(super) fn at_loss(&self, confirmed: bool) -> Self {
        let mut report = self.clone();
        report.lost = true;
        if self.enabled && self.fault != FaultStatus::Unreadable {
            report.fault = if confirmed { FaultStatus::Pending } else { FaultStatus::Simulated };
        }
        report
    }

    /// Notes one faulting address of the `kind` (an index of
    /// [`ADDRESS_KINDS`]).
    pub(super) fn note_address_kind(&mut self, kind: usize) {
        self.address_kinds |= 1 << kind.min(ADDRESS_KINDS.len() - 1);
    }

    /// A loss was seen by this report's device.
    pub fn after_loss(&self) -> bool {
        self.lost
    }

    /// The row where the session's own lines say the card was lost: a
    /// report still saying no loss is the one saved at the start, its write
    /// at the loss having failed (an open-file limit reached, #2970).
    pub fn text_at_known_loss(&self) -> String {
        if self.fault == FaultStatus::NotRequested {
            "asked for; not saved at the loss".into()
        } else {
            self.text()
        }
    }

    /// The crash report's "Driver fault report" row.
    pub fn text(&self) -> String {
        let kinds: Vec<&str> = ADDRESS_KINDS
            .iter()
            .enumerate()
            .filter(|(i, _)| self.address_kinds & (1 << i) != 0)
            .map(|(_, kind)| *kind)
            .collect();
        let read = || {
            let mut text = format!("{} address{}", self.addresses, if self.addresses == 1 { "" } else { "es" });
            if !kinds.is_empty() {
                text.push_str(&format!(" ({})", kinds.join(", ")));
            }
            text.push_str(&format!(
                ", {} vendor record{}",
                self.vendors,
                if self.vendors == 1 { "" } else { "s" }
            ));
            text
        };
        match self.fault {
            FaultStatus::Unsupported => "not offered by the driver".into(),
            FaultStatus::Disabled => "offered by the driver, not asked for".into(),
            FaultStatus::NotRequested => "asked for; no loss".into(),
            FaultStatus::Unreadable => "asked for; not readable after a loss (no fence for it at device open)".into(),
            FaultStatus::Pending => "asked for; not read yet".into(),
            FaultStatus::Simulated => "not read: the loss was simulated".into(),
            FaultStatus::Unconfirmed => "not read: Vulkan did not confirm the loss".into(),
            FaultStatus::Failed => "the driver's query failed".into(),
            FaultStatus::NoDetail => "read: the driver gave no detail".into(),
            FaultStatus::Collected => format!("read: {}", read()),
            FaultStatus::Truncated => format!("read, cut to the limit: {}", read()),
        }
    }

    /// The report on disk: numbers only, so that the reader rebuilds its
    /// words from the fixed ones here ([`Report::decode_public`]) and a
    /// changed file cannot publish a text of its own.
    pub fn encode_public(&self) -> String {
        format!(
            "f1 {} {} {} {} {} {} {}\n",
            u8::from(self.offered),
            u8::from(self.enabled),
            self.fault as u8,
            self.addresses,
            self.vendors,
            self.address_kinds,
            u8::from(self.lost)
        )
    }

    /// The report of [`Report::encode_public`]; `None` for anything else.
    pub fn decode_public(text: &str) -> Option<Self> {
        if text.len() > 128 {
            return None;
        }
        let mut fields = text.split_whitespace();
        if fields.next()? != "f1" {
            return None;
        }
        let numbers: Vec<u32> = fields.map(str::parse).collect::<Result<_, _>>().ok()?;
        let [offered, enabled, fault, addresses, vendors, kinds, lost] = numbers.as_slice() else {
            return None;
        };
        if *offered > 1
            || *enabled > 1
            || *lost > 1
            || *addresses > MAX_ADDRESSES
            || *vendors > MAX_VENDORS
            || *kinds >= 1 << ADDRESS_KINDS.len()
        {
            return None;
        }
        Some(Self {
            offered: *offered == 1,
            enabled: *enabled == 1,
            fault: *STATUSES.get(*fault as usize)?,
            addresses: *addresses,
            vendors: *vendors,
            address_kinds: *kinds,
            lost: *lost == 1,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_saved_before_a_known_loss_never_says_no_loss() {
        let mut report = Report::at_start(true, true);
        assert_eq!(report.text(), "asked for; no loss");
        assert_eq!(report.text_at_known_loss(), "asked for; not saved at the loss");
        report.fault = FaultStatus::NoDetail;
        assert_eq!(report.text_at_known_loss(), report.text());
        assert_eq!(Report::at_start(false, false).text_at_known_loss(), "not offered by the driver");
    }

    #[test]
    fn statuses_are_numbered_in_their_order() {
        for (i, status) in STATUSES.iter().enumerate() {
            assert_eq!(*status as usize, i);
        }
    }

    #[test]
    fn the_fault_report_round_trips_and_refuses_text_and_unbounded_counts() {
        let mut report = Report {
            fault: FaultStatus::Collected,
            addresses: 3,
            vendors: 1,
            ..Report::at_start(true, true)
        };
        report.note_address_kind(1);
        report.note_address_kind(3);
        let encoded = report.encode_public();
        assert_eq!(encoded, "f1 1 1 6 3 1 10 0\n");
        assert_eq!(Report::decode_public(&encoded), Some(report.clone()));
        assert_eq!(
            report.text(),
            "read: 3 addresses (write-invalid, instruction pointer), 1 vendor record"
        );
        for bad in [
            "",
            "f1 1 1 6 3 1 10",
            "f1 1 1 6 3 1 10 0 0",
            "v1 1 1 6 3 1 10 0",
            "f1 2 1 6 3 1 10 0",
            "f1 1 1 11 3 1 10 0",
            "f1 1 1 6 1025 1 10 0",
            "f1 1 1 6 3 257 10 0",
            "f1 1 1 6 3 1 32 0",
            "f1 1 1 6 3 1 10 2",
            "f1 1 1 6 3 1 0xdeadbeef 0",
            "f1 1 1 6 3 1 10 private-text",
        ] {
            assert_eq!(Report::decode_public(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_loss_reads_the_report_only_where_it_was_asked_for_and_real() {
        let on = Report::at_start(true, true);
        assert!(!on.after_loss());
        assert_eq!(on.at_loss(true).fault, FaultStatus::Pending);
        assert_eq!(on.at_loss(false).fault, FaultStatus::Simulated);
        assert!(on.at_loss(false).after_loss());
        // offered but not asked for, or not offered: the loss changes nothing
        assert_eq!(Report::at_start(true, false).at_loss(true).fault, FaultStatus::Disabled);
        assert_eq!(Report::at_start(false, false).at_loss(true).fault, FaultStatus::Unsupported);
        assert_eq!(Report::at_start(false, false).text(), "not offered by the driver");
    }

    #[test]
    fn every_loss_is_kept_on_the_report_whatever_its_status() {
        for at_start in [
            Report::at_start(false, false),
            Report::at_start(true, false),
            Report::at_start(true, true),
            Report::at_start(true, true).unreadable(),
        ] {
            assert!(!at_start.after_loss(), "{at_start:?}");
            for confirmed in [true, false] {
                let lost = at_start.at_loss(confirmed);
                assert!(lost.after_loss(), "{lost:?}");
                assert_eq!(Report::decode_public(&lost.encode_public()), Some(lost.clone()));
            }
        }
        // not asked for, lost: the row keeps its words and is still shown
        let lost = Report::at_start(true, false).at_loss(true);
        assert_eq!(lost.encode_public(), "f1 1 0 1 0 0 0 1\n");
        assert_eq!(lost.text_at_known_loss(), "offered by the driver, not asked for");
    }

    #[test]
    fn a_report_with_nothing_to_read_it_says_so_and_never_not_asked_for() {
        let unreadable = Report::at_start(true, true).unreadable();
        assert_eq!(
            unreadable.text(),
            "asked for; not readable after a loss (no fence for it at device open)"
        );
        // the loss keeps the reason: nothing was read, and nothing is pending
        assert_eq!(unreadable.at_loss(true).fault, FaultStatus::Unreadable);
        assert_eq!(unreadable.at_loss(true).text_at_known_loss(), unreadable.text());
        // only a device opened with the report can lack its reader
        assert_eq!(Report::at_start(true, false).unreadable(), Report::at_start(true, false));
    }
}
