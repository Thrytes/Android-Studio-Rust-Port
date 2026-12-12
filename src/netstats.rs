//! Parsers for the network panel.
//!
//! The panel is fed by two adb shell commands: `cat /proc/net/dev` for the
//! per-interface counters and `dumpsys netstats detail` for per-uid totals.
//! Both are plain text produced by the device, so the parsers here are
//! deliberately forgiving: unknown lines are skipped, missing counters count
//! as zero, and malformed input yields an empty result instead of a panic.

/// Receive/transmit counters for one network interface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InterfaceStats {
    pub name: String,
    pub rx_bytes: u64,
    pub tx_bytes: u64,
    pub rx_packets: u64,
    pub tx_packets: u64,
}

/// Parse Linux `/proc/net/dev`.
///
/// The file starts with two header lines (`Inter-| Receive | Transmit` and
/// the column names) followed by one `name: values...` line per interface.
/// After the name, field 1 is rx bytes, field 2 rx packets, field 9 tx bytes
/// and field 10 tx packets; the error/drop columns in between are ignored.
/// Lines whose first ten counters are not all numbers are skipped, so the
/// two header lines fall out naturally (they contain no `:`).
pub fn parse_proc_net_dev(text: &str) -> Vec<InterfaceStats> {
    let mut stats = Vec::new();
    for line in text.lines() {
        let Some((name, counters)) = line.split_once(':') else {
            continue;
        };
        let name = name.trim();
        if name.is_empty() {
            continue;
        }
        // Only the tenth field is needed, so trailing junk after the
        // counters we care about does not invalidate the line.
        let fields: Vec<u64> = match counters
            .split_whitespace()
            .take(10)
            .map(|field| field.parse::<u64>())
            .collect()
        {
            Ok(fields) => fields,
            Err(_) => continue,
        };
        if fields.len() < 10 {
            continue;
        }
        stats.push(InterfaceStats {
            name: name.to_string(),
            rx_bytes: fields[0],
            rx_packets: fields[1],
            tx_bytes: fields[8],
            tx_packets: fields[9],
        });
    }
    stats
}

/// Byte counters charged to one Android uid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UidTraffic {
    pub uid: u32,
    pub rx_bytes: u64,
    pub tx_bytes: u64,
}

/// Parse `dumpsys netstats detail` output into per-uid totals.
///
/// Every line mentioning `uid=` is scanned for `key=value` tokens; the
/// `rxBytes` and `txBytes` values are summed per uid across all sets, tags
/// and interfaces, so the same uid commonly appears on several lines. Lines
/// without a valid uid are skipped, and a missing (or unparsable) counter
/// simply contributes zero. Results keep the order in which uids first
/// appeared.
pub fn parse_netstats(text: &str) -> Vec<UidTraffic> {
    let mut traffic: Vec<UidTraffic> = Vec::new();
    for line in text.lines() {
        if !line.contains("uid=") {
            continue;
        }
        let mut uid = None;
        let mut rx_bytes = 0u64;
        let mut tx_bytes = 0u64;
        for token in line.split_whitespace() {
            let Some((key, value)) = token.split_once('=') else {
                continue;
            };
            match key {
                "uid" => uid = value.parse::<u32>().ok(),
                "rxBytes" => rx_bytes = value.parse::<u64>().unwrap_or(0),
                "txBytes" => tx_bytes = value.parse::<u64>().unwrap_or(0),
                _ => {}
            }
        }
        let Some(uid) = uid else {
            continue;
        };
        match traffic.iter_mut().find(|entry| entry.uid == uid) {
            Some(entry) => {
                entry.rx_bytes = entry.rx_bytes.saturating_add(rx_bytes);
                entry.tx_bytes = entry.tx_bytes.saturating_add(tx_bytes);
            }
            None => traffic.push(UidTraffic {
                uid,
                rx_bytes,
                tx_bytes,
            }),
        }
    }
    traffic
}

/// Difference between two samples of the same uid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrafficDelta {
    pub rx_bytes: i64,
    pub tx_bytes: i64,
}

/// Counters gained between `before` and `after`.
///
/// Returns `None` when the samples belong to different uids or when either
/// counter went backwards: the device rebased its counters (reboot, uid
/// bucket reset), so the difference would be garbage rather than traffic.
pub fn delta(before: &UidTraffic, after: &UidTraffic) -> Option<TrafficDelta> {
    if before.uid != after.uid {
        return None;
    }
    let rx = after.rx_bytes.checked_sub(before.rx_bytes)?;
    let tx = after.tx_bytes.checked_sub(before.tx_bytes)?;
    // Byte counters stay far below i64::MAX; saturate instead of wrapping
    // so absurd input cannot turn a positive delta negative.
    let to_i64 = |value: u64| value.min(i64::MAX as u64) as i64;
    Some(TrafficDelta {
        rx_bytes: to_i64(rx),
        tx_bytes: to_i64(tx),
    })
}

/// Format a byte count for the panel: `512 B`, `1.5 KB`, `2.3 MB`.
///
/// Decimal units (1 KB = 1000 B) match how Android's own settings UI
/// reports traffic. Values below one kilobyte have no decimal.
pub fn human_bytes(bytes: u64) -> String {
    const UNITS: [&str; 7] = ["B", "KB", "MB", "GB", "TB", "PB", "EB"];
    if bytes < 1000 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1000.0 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    // One decimal is all the panel shows, so promote when rounding would
    // print "1000.0 KB" instead of "1.0 MB".
    if value >= 999.95 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    format!("{:.1} {}", value, UNITS[unit])
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROC_NET_DEV: &str = "\
Inter-|   Receive                                                |  Transmit
 face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed
    lo: 1234567    8901       0    0    0     0          0         0  1234567    8901       0    0    0     0       0          0
  wlan0:  1048576    2048       0    0    0     0          0         0   524288    1024       0    0    0     0       0          0
rmnet_data0: 98765      432       1    2    0     0          0         0    54321     210       0    0    0     0       0          0
";

    const NETSTATS: &str = "\
Active interfaces:
  iface=wlan0 ident=[{type=WIFI, subType=COMBINED, networkId=\"Wifi\"}]

Dev stats:
  Pending bytes: 0
  Historical stats:
    ident=[{type=WIFI, subType=COMBINED, networkId=\"Wifi\"}]
    uid=1073 set=DEFAULT tag=0x0 rxBytes=18342 rxPackets=123 txBytes=9210 txPackets=88
    uid=1000 set=DEFAULT tag=0x0 rxBytes=4096 rxPackets=32 txBytes=2048 txPackets=16
    uid=1073 set=FOREGROUND tag=0x0 rxBytes=1000 rxPackets=10 txBytes=500 txPackets=5

UID stats:
  uid=10123 rxBytes=555 txBytes=666
";

    #[test]
    fn proc_net_dev_parses_interfaces() {
        let interfaces = parse_proc_net_dev(PROC_NET_DEV);
        assert_eq!(interfaces.len(), 3);
        assert_eq!(interfaces[0].name, "lo");
        assert_eq!(
            interfaces[1],
            InterfaceStats {
                name: "wlan0".to_string(),
                rx_bytes: 1048576,
                tx_bytes: 524288,
                rx_packets: 2048,
                tx_packets: 1024,
            }
        );
        assert_eq!(interfaces[2].name, "rmnet_data0");
        assert_eq!(interfaces[2].rx_bytes, 98765);
        assert_eq!(interfaces[2].tx_packets, 210);
    }

    #[test]
    fn proc_net_dev_skips_headers_and_garbage() {
        let inputs = [
            "",
            "Inter-| Receive | Transmit\n face |bytes packets errs drop",
            "garbage without a colon",
            "wlan0: not numbers",
            "wlan0: 1 2 3",
            ": 1 2 3 4 5 6 7 8 9 10",
        ];
        for input in inputs {
            assert!(parse_proc_net_dev(input).is_empty(), "{input:?}");
        }
        // Trailing junk after the counters we read does not invalidate a line.
        let trailing = parse_proc_net_dev("wlan0: 1 2 3 4 5 6 7 8 9 10 ?");
        assert_eq!(trailing.len(), 1);
        assert_eq!(trailing[0].tx_bytes, 9);
    }

    #[test]
    fn netstats_aggregates_per_uid() {
        let traffic = parse_netstats(NETSTATS);
        assert_eq!(
            traffic,
            vec![
                UidTraffic {
                    uid: 1073,
                    rx_bytes: 19342,
                    tx_bytes: 9710,
                },
                UidTraffic {
                    uid: 1000,
                    rx_bytes: 4096,
                    tx_bytes: 2048,
                },
                UidTraffic {
                    uid: 10123,
                    rx_bytes: 555,
                    tx_bytes: 666,
                },
            ]
        );
    }

    #[test]
    fn netstats_tolerates_whitespace_and_missing_fields() {
        let text = "\
  uid=42    rxBytes=100
uid=43 txBytes=7
uid=44
uid=45 rxBytes=1 txBytes=2 extra=ignored
uid=46 rxBytes=oops txBytes=3";
        assert_eq!(
            parse_netstats(text),
            vec![
                UidTraffic {
                    uid: 42,
                    rx_bytes: 100,
                    tx_bytes: 0,
                },
                UidTraffic {
                    uid: 43,
                    rx_bytes: 0,
                    tx_bytes: 7,
                },
                UidTraffic {
                    uid: 44,
                    rx_bytes: 0,
                    tx_bytes: 0,
                },
                UidTraffic {
                    uid: 45,
                    rx_bytes: 1,
                    tx_bytes: 2,
                },
                UidTraffic {
                    uid: 46,
                    rx_bytes: 0,
                    tx_bytes: 3,
                },
            ]
        );
    }

    #[test]
    fn netstats_skips_lines_without_a_valid_uid() {
        for input in [
            "",
            "Dev stats:\n  Pending bytes: 0",
            "uid=abc rxBytes=5",
            "uid= rxBytes=5",
        ] {
            assert!(parse_netstats(input).is_empty(), "{input:?}");
        }
    }

    #[test]
    fn delta_reports_increase() {
        let before = UidTraffic {
            uid: 7,
            rx_bytes: 100,
            tx_bytes: 50,
        };
        let after = UidTraffic {
            uid: 7,
            rx_bytes: 160,
            tx_bytes: 90,
        };
        assert_eq!(
            delta(&before, &after),
            Some(TrafficDelta {
                rx_bytes: 60,
                tx_bytes: 40,
            })
        );
        // An unchanged sample is a valid zero delta, not None.
        assert_eq!(
            delta(&before, &before),
            Some(TrafficDelta {
                rx_bytes: 0,
                tx_bytes: 0,
            })
        );
    }

    #[test]
    fn delta_rejects_uid_change_and_counter_reset() {
        let before = UidTraffic {
            uid: 7,
            rx_bytes: 100,
            tx_bytes: 50,
        };
        let other_uid = UidTraffic {
            uid: 8,
            rx_bytes: 200,
            tx_bytes: 80,
        };
        assert_eq!(delta(&before, &other_uid), None);

        let rx_reset = UidTraffic {
            uid: 7,
            rx_bytes: 10,
            tx_bytes: 60,
        };
        assert_eq!(delta(&before, &rx_reset), None);

        let tx_reset = UidTraffic {
            uid: 7,
            rx_bytes: 120,
            tx_bytes: 5,
        };
        assert_eq!(delta(&before, &tx_reset), None);
    }

    #[test]
    fn human_bytes_boundaries() {
        assert_eq!(human_bytes(0), "0 B");
        assert_eq!(human_bytes(512), "512 B");
        assert_eq!(human_bytes(999), "999 B");
        assert_eq!(human_bytes(1000), "1.0 KB");
        assert_eq!(human_bytes(1500), "1.5 KB");
        assert_eq!(human_bytes(1_500_000), "1.5 MB");
        assert_eq!(human_bytes(2_300_000), "2.3 MB");
    }

    #[test]
    fn human_bytes_promotes_before_printing_1000() {
        assert_eq!(human_bytes(999_999), "1.0 MB");
        assert_eq!(human_bytes(1_000_000), "1.0 MB");
    }
}
