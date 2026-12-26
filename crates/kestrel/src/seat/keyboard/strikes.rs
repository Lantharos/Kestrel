use std::collections::HashMap;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, SyncSender},
};
use std::thread;
use std::time::Duration;

use futures_lite::StreamExt;
use libpulse_binding::{
    def::BufferAttr,
    sample::{Format, Spec},
    stream::Direction,
};
use libpulse_simple_binding::Simple;
use zbus::{Connection, proxy};

const BLOCK: usize = 480;
const KINDS: [&str; 5] = ["key", "space", "enter", "backspace", "click"];
type Samples = HashMap<String, Vec<Vec<u8>>>;

#[proxy(
    interface = "com.lantharos.Roof.Extensions",
    default_service = "com.lantharos.Roof.Extensions",
    default_path = "/com/lantharos/Roof/Extensions"
)]
trait Source {
    fn input_samples(&self) -> zbus::Result<(Samples, f64, f64)>;
    #[zbus(signal)]
    fn input_samples_changed(&self) -> zbus::Result<()>;
}

enum Action {
    Replace(Bank),
    Play(usize),
}

#[derive(Default)]
struct Bank {
    clips: [Vec<Arc<[i16]>>; 5],
    levels: [f32; 2],
}

impl Bank {
    fn from((mut samples, keys, clicks): (Samples, f64, f64)) -> Self {
        let clips = KINDS.map(|name| {
            samples
                .remove(name)
                .unwrap_or_default()
                .into_iter()
                .take(8)
                .filter(|clip| !clip.is_empty() && clip.len() <= 192000 && clip.len() % 4 == 0)
                .map(|clip| {
                    clip.as_chunks::<2>()
                        .0
                        .iter()
                        .map(|v| i16::from_le_bytes([v[0], v[1]]))
                        .collect()
                })
                .collect()
        });
        Self {
            clips,
            levels: [keys, clicks].map(|level| level.clamp(0., 1.) as f32),
        }
    }
}

#[derive(Clone)]
pub(crate) struct Strikes {
    enabled: Arc<AtomicBool>,
    send: SyncSender<Action>,
}

impl Default for Strikes {
    fn default() -> Self {
        let (send, receive) = mpsc::sync_channel(32);
        let enabled = Arc::new(AtomicBool::new(false));
        thread::spawn(move || play(receive));
        Self { enabled, send }
    }
}

impl Strikes {
    pub(crate) async fn follow(self, connection: &Connection) -> zbus::Result<()> {
        follow(connection, self.send, self.enabled).await
    }
    fn strike(&self, kind: usize) {
        if self.enabled.load(Ordering::Relaxed) {
            let _ = self.send.try_send(Action::Play(kind));
        }
    }
    pub(crate) fn key(&self, key: u32) {
        self.strike(match key {
            57 => 1,
            28 | 96 => 2,
            14 => 3,
            113..=116 => return,
            _ => 0,
        });
    }
    pub(crate) fn click(&self) {
        self.strike(4);
    }
}

async fn follow(
    connection: &Connection,
    send: SyncSender<Action>,
    enabled: Arc<AtomicBool>,
) -> zbus::Result<()> {
    let proxy = SourceProxy::new(connection).await?;
    let mut owners = proxy.inner().receive_owner_changed().await?;
    let mut changes = proxy.receive_input_samples_changed().await?;
    loop {
        let bank = proxy
            .input_samples()
            .await
            .map(Bank::from)
            .unwrap_or_default();
        let active = bank.clips.iter().any(|clips| !clips.is_empty())
            && bank.levels.iter().any(|volume| *volume > 0.);
        if send.send(Action::Replace(bank)).is_err() {
            break;
        }
        enabled.store(active, Ordering::Relaxed);
        if !futures_lite::future::or(async { owners.next().await.is_some() }, async {
            changes.next().await.is_some()
        })
        .await
        {
            break;
        }
    }
    Ok(())
}

struct Voice {
    clip: Arc<[i16]>,
    position: usize,
    gain: f32,
}

fn play(receiver: Receiver<Action>) {
    let mut bank = Bank::default();
    let mut choices = [0usize; 5];
    let mut voices = Vec::<Voice>::with_capacity(16);
    let mut stream = None;
    let spec = Spec {
        format: Format::S16le,
        rate: 48000,
        channels: 2,
    };
    let attr = BufferAttr {
        maxlength: u32::MAX,
        tlength: BLOCK as u32 * 4,
        prebuf: BLOCK as u32 * 2,
        minreq: BLOCK as u32 * 2,
        fragsize: u32::MAX,
    };
    loop {
        let first = if voices.is_empty() {
            let action = if stream.is_some() {
                match receiver.recv_timeout(Duration::from_secs(3)) {
                    Ok(action) => action,
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        stream = None;
                        continue;
                    }
                    Err(_) => break,
                }
            } else {
                let Ok(action) = receiver.recv() else { break };
                action
            };
            Some(action)
        } else {
            None
        };
        for action in first.into_iter().chain(receiver.try_iter()) {
            match action {
                Action::Replace(next) => {
                    bank = next;
                    voices.clear();
                }
                Action::Play(kind) => {
                    let clips = &bank.clips[kind];
                    let gain = bank.levels[usize::from(kind == 4)];
                    if gain > 0. && !clips.is_empty() && voices.len() < 16 {
                        let index = choices[kind] % clips.len();
                        choices[kind] = index + 1;
                        voices.push(Voice {
                            clip: clips[index].clone(),
                            position: 0,
                            gain,
                        });
                    }
                }
            }
        }
        if voices.is_empty() {
            continue;
        }
        let mut block = [0f32; BLOCK];
        voices.retain_mut(|voice| {
            for (dst, src) in block.iter_mut().zip(&voice.clip[voice.position..]) {
                *dst += f32::from(*src) * voice.gain;
            }
            voice.position += BLOCK;
            voice.position < voice.clip.len()
        });
        let mut bytes = [0; BLOCK * 2];
        for (out, value) in bytes.as_chunks_mut::<2>().0.iter_mut().zip(block) {
            out.copy_from_slice(&(value as i16).to_le_bytes());
        }
        if stream.is_none() {
            stream = Simple::new(
                None,
                "Kestrel",
                Direction::Playback,
                None,
                "Input",
                &spec,
                None,
                Some(&attr),
            )
            .ok();
        }
        if !stream.as_ref().is_some_and(|s| s.write(&bytes).is_ok()) {
            voices.clear();
            stream = None;
        }
    }
}
