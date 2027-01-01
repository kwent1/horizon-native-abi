//! Stateful server logic shared by the two-sided and dedicated-server fixtures.
//! The same source is compiled as pinned Rust and as a generated native ABI guest.
use mod_api::*;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
};

pub struct State {
    id: &'static str,
    server: Arc<AtomicU32>,
}

impl State {
    pub fn new(id: &'static str) -> Self {
        Self {
            id,
            server: Default::default(),
        }
    }

    pub fn register(&self, registrar: &mut dyn Registrar, client: Option<Arc<AtomicU32>>) {
        let channel = PayloadId(format!("{}:counter", self.id));
        let server = Arc::new(ServerPayload {
            channel: channel.clone(),
            value: self.server.clone(),
        });
        let mut event = registrar.payload_handlers();
        let mut payloads = event.registrar("1");
        if let Some(client) = client {
            payloads.play_bidirectional(channel, server, Some(Arc::new(ClientPayload(client))));
        } else {
            payloads.play_raw(channel, Some(server));
        }
    }

    pub fn started(&self, dedicated: bool) {
        // A new server resets the live counter. Loading a player restores its saved value.
        self.server
            .store(if dedicated { 100 } else { 200 }, Ordering::Relaxed);
    }

    pub fn stopping(&self) {
        self.server.fetch_add(1000, Ordering::Relaxed);
    }

    fn player_file(&self, directory: &Path, player: u128) -> PathBuf {
        let uuid = format!("{player:032x}");
        directory.join(format!(
            "{}-{}-{}-{}-{}.{}",
            &uuid[..8],
            &uuid[8..12],
            &uuid[12..16],
            &uuid[16..20],
            &uuid[20..],
            self.id,
        ))
    }

    pub fn save(&self, event: &PlayerSaveToFileEvent<'_>) {
        let value = self.server.load(Ordering::Relaxed);
        fs::write(
            self.player_file(event.directory, event.player),
            format!("{value}:{}", event.name),
        )
        .unwrap();
    }

    pub fn load(&self, event: &PlayerLoadFromFileEvent<'_>) {
        let bytes = fs::read_to_string(self.player_file(event.directory, event.player)).unwrap();
        let (value, name) = bytes.split_once(':').unwrap();
        assert_eq!(name, event.name);
        self.server.store(value.parse().unwrap(), Ordering::Relaxed);
    }

    pub fn add_reload(&self, event: &mut AddServerReloadListenersEvent<'_>) {
        let id = Identifier::parse(&format!("{}:rules", self.id)).unwrap();
        let resource = Identifier::parse(&format!("{}:counter", self.id)).unwrap();
        event
            .listeners
            .add_listener(
                id,
                FileToIdConverter::json(self.id).unwrap(),
                Arc::new(Rules {
                    resource,
                    counter: self.server.clone(),
                }),
            )
            .unwrap();
    }
}

struct ServerPayload {
    channel: PayloadId,
    value: Arc<AtomicU32>,
}
impl IPayloadHandler for ServerPayload {
    fn handle(
        &self,
        payload: PayloadBytes,
        context: &mut dyn IPayloadContext,
    ) -> Result<(), PayloadHandleError> {
        if context.flow() != PayloadDirection::ToServer
            || context.protocol() != PayloadProtocol::Play
        {
            return Err(PayloadHandleError::Failed(
                "expected play on the server".into(),
            ));
        }
        let delta = decode(payload)?;
        let value = self.value.fetch_add(delta, Ordering::Relaxed) + delta;
        context
            .reply(&self.channel, PayloadBytes(value.to_le_bytes().to_vec()))
            .map_err(|error| PayloadHandleError::Failed(format!("{error:?}")))?;
        Ok(())
    }
}

struct ClientPayload(Arc<AtomicU32>);
impl IPayloadHandler for ClientPayload {
    fn handle(
        &self,
        payload: PayloadBytes,
        context: &mut dyn IPayloadContext,
    ) -> Result<(), PayloadHandleError> {
        if context.flow() != PayloadDirection::ToClient
            || context.protocol() != PayloadProtocol::Play
        {
            return Err(PayloadHandleError::Failed(
                "expected play on the client".into(),
            ));
        }
        self.0.store(decode(payload)?, Ordering::Relaxed);
        Ok(())
    }
}

fn decode(payload: PayloadBytes) -> Result<u32, PayloadHandleError> {
    let bytes = payload
        .0
        .try_into()
        .map_err(|_| PayloadHandleError::Failed("expected four bytes".into()))?;
    Ok(u32::from_le_bytes(bytes))
}

struct Rules {
    resource: Identifier,
    counter: Arc<AtomicU32>,
}
impl ServerReloadListener for Rules {
    fn prepare(
        &self,
        context: &ServerReloadContext,
    ) -> Result<Box<dyn ReloadApply>, ReloadResourceError> {
        let bytes = context
            .read(&self.resource)
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .and_then(|text| text.parse::<u32>().ok())
            .ok_or_else(|| {
                ReloadResourceError::new(
                    self.resource.clone(),
                    std::io::Error::new(std::io::ErrorKind::InvalidData, "expected a counter"),
                )
            })?;
        let counter = self.counter.clone();
        Ok(<dyn ReloadApply>::new(move || {
            counter.store(bytes, Ordering::Relaxed);
        }))
    }
}
