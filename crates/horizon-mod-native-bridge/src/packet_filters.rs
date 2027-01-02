//! Two load-time, native-only packet selections. Keep the published v8 subscription answer and
//! descriptor unchanged; v9 native guests additionally answer this call when either body hook is
//! subscribed. Each direction is an independent optional list: None hears all, Some([]) none.
use super::wire;

/// Native-only transport control; ordinary exports are below 0x4000_0000.
pub(super) const QUERY: u32 = 0xffff_ff05;
#[cfg(feature = "host")]
pub(super) const SINCE: u32 = 9;

/// Ample for the play catalog; check before copying guest-controlled data, as for the wasm section.
const MAX_BYTES: usize = 64 * 1024;

#[cfg(feature = "guest")]
pub(super) fn encode(
    client: Option<&[String]>,
    serverbound: Option<&[&str]>,
) -> Result<Vec<u8>, wire::WireError> {
    let mut writer = wire::Writer::new();
    writer.limit(MAX_BYTES);
    writer.put_opt(client);
    writer.put_opt(serverbound);
    match writer.error() {
        Some(why) => Err(why),
        None => Ok(writer.into_bytes()),
    }
}

#[cfg(feature = "host")]
type Owned = (Option<Vec<String>>, Option<Vec<String>>);

#[cfg(feature = "host")]
pub(super) fn read(reader: &mut wire::Reader<'_>) -> Result<Owned, wire::WireError> {
    if reader.rest().len() > MAX_BYTES {
        return Err(wire::WireError::Length);
    }
    let result = reader.take()?;
    if !reader.rest().is_empty() {
        return Err(wire::WireError::Trailing);
    }
    Ok(result)
}

#[cfg(feature = "host")]
pub(super) struct Selections {
    pub(super) client: Option<Box<[String]>>,
    pub(super) serverbound: Option<&'static [&'static str]>,
}

#[cfg(feature = "host")]
impl Selections {
    /// The server Hooks contract returns static names. Pin only the byte-checked metadata of an
    /// accepted process-lifetime native module, never a guest pointer or an unvalidated reply.
    pub(super) fn new((client, server): Owned) -> Self {
        let serverbound = server.map(|names| {
            let names: Vec<&'static str> = names
                .into_iter()
                .map(|name| &*Box::leak(name.into_boxed_str()))
                .collect();
            &*Box::leak(names.into_boxed_slice())
        });
        Self {
            client: client.map(Vec::into_boxed_slice),
            serverbound,
        }
    }
}

#[cfg(all(test, feature = "host", feature = "guest"))]
mod tests {
    use super::*;

    #[test]
    fn packet_selection_preserves_each_absent_empty_and_filtered_list() {
        let names = [String::from("ping"), String::from("my_mod:reply")];
        for client in [None, Some(&[][..]), Some(&names[..])] {
            for server in [None, Some(&[][..]), Some(&["sign_update", "other:ack"][..])] {
                let bytes = encode(client, server).unwrap();
                let (c, s) = read(&mut wire::Reader::new(&bytes)).unwrap();
                assert_eq!(c.as_deref(), client);
                assert_eq!(
                    s.as_ref()
                        .map(|s| s.iter().map(String::as_str).collect::<Vec<_>>())
                        .as_deref(),
                    server
                );
            }
        }
        assert!(
            wire::PROTOCOL
                .iter()
                .all(|(_, value)| *value != u64::from(QUERY))
        );
    }

    #[test]
    fn packet_selection_refuses_invalid_and_oversize_replies_before_installing_filters() {
        let encoded = encode(Some(&["ping".into()]), Some(&["move"])).unwrap();
        for end in 0..encoded.len() {
            assert!(read(&mut wire::Reader::new(&encoded[..end])).is_err());
        }
        let corrupt = [
            vec![0, 2],                              // unknown option tag
            vec![1, 255, 255, 255, 255, 0],          // count outgrows input
            vec![1, 1, 0, 0, 0, 1, 0, 0, 0, 255, 0], // invalid UTF-8
            vec![0, 0, 1],                           // trailing data
            vec![0; MAX_BYTES + 1],
        ];
        for bytes in corrupt {
            assert!(read(&mut wire::Reader::new(&bytes)).is_err());
        }
        let fits = "a".repeat(MAX_BYTES - 10); // two tags, one list count, one string length
        assert_eq!(encode(None, Some(&[&fits])).unwrap().len(), MAX_BYTES);
        assert_eq!(
            encode(Some(&[fits + "a"]), None),
            Err(wire::WireError::Length)
        );
    }
}
