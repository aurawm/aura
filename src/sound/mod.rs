//! Makes impacts heard.
//!
//! A thread of its own talks to the sound server, so whatever goes wrong there
//! costs the sound and nothing else. It connects when a window is picked up, which
//! gives the sound card time to wake up, and hangs up when nothing can hit
//! anything any more. The protocol is the one of PulseAudio, which PipeWire speaks
//! as well.

use std::io::{BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use pulseaudio::protocol::{self, Command, Prop, Props};
use tracing::{info, warn};

use crate::config;

mod knock;

pub use knock::Knock;
use knock::{RATE, Ringing};

/// How long the connection stays open after the last word from aura.
const LINGER: Duration = Duration::from_secs(1);
/// A sound that is later than this no longer belongs to what is on the screen.
const TOO_LATE: Duration = Duration::from_millis(150);
/// How long to leave a server alone that could not be reached.
const RETRY: Duration = Duration::from_secs(10);
/// A server that says nothing for this long is not going to.
const PATIENCE: Duration = Duration::from_secs(2);
/// How far ahead of the speakers samples are handed over, and how many at a time,
/// in ms. The picture that goes with a sound takes a moment as well.
const AHEAD: u32 = 25;
const PORTION: u32 = 10;

const COOKIE_LENGTH: usize = 256;
const CHANNELS: usize = 2;
const FRAME: usize = CHANNELS * size_of::<f32>();

enum Order {
    /// Something may hit something soon.
    StandBy,
    Play(Knock, config::Sound, Instant),
}

/// The way to the sound server, which may not be there.
#[derive(Default)]
pub struct Sound {
    orders: Option<SyncSender<Order>>,
}

impl Sound {
    /// Has to be called again and again for as long as there may be an impact.
    pub fn stand_by(&mut self, style: &config::Sound) {
        if style.volume > 0.0 {
            self.order(Order::StandBy);
        }
    }

    pub fn play(&mut self, knock: Knock, style: &config::Sound) {
        if style.volume > 0.0 && knock.speed > 0.0 {
            self.order(Order::Play(knock, style.clone(), Instant::now()));
        }
    }

    fn order(&mut self, order: Order) {
        let orders = self.orders.get_or_insert_with(|| {
            let (orders, inbox) = sync_channel(64);
            let thread = thread::Builder::new().name("sound".into());
            if let Err(err) = thread.spawn(move || run(&inbox)) {
                warn!("impacts are silent: {err}");
            }
            orders
        });
        // If the thread is stuck there is no point in waiting for it.
        let _ = orders.try_send(order);
    }
}

fn run(orders: &Receiver<Order>) {
    let mut has_complained = false;
    while let Ok(order) = orders.recv() {
        let mut sounds = Mix::default();
        sounds.add(order);
        let result = Server::connect().and_then(|server| {
            has_complained = false;
            play(orders, sounds, server)
        });
        let Err(err) = result else {
            continue;
        };
        if !has_complained {
            info!("impacts are silent: {err:#}");
            has_complained = true;
        }
        let retry = Instant::now() + RETRY;
        loop {
            let left = retry.saturating_duration_since(Instant::now());
            match orders.recv_timeout(left) {
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }
}

/// Plays whatever is ordered until there is nothing left to do.
fn play(orders: &Receiver<Order>, mut sounds: Mix, mut server: Server) -> Result<()> {
    let mut last_order = Instant::now();
    loop {
        let wanted = server.wait()?;
        for order in orders.try_iter() {
            last_order = Instant::now();
            sounds.add(order);
        }
        if sounds.is_empty() && last_order.elapsed() > LINGER {
            return Ok(());
        }
        server.write(&sounds.take(wanted / FRAME))?;
    }
}

/// Sounds that have not been heard to the end yet.
#[derive(Default)]
struct Mix(Vec<Ringing>);

impl Mix {
    fn add(&mut self, order: Order) {
        if let Order::Play(knock, style, since) = order
            && since.elapsed() < TOO_LATE
        {
            self.0.push(knock.sound(&style));
        }
    }

    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The next `frames` samples for each side, as the server wants them.
    fn take(&mut self, frames: usize) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(frames * FRAME);
        for _ in 0..frames {
            let mut sum = [0.0; CHANNELS];
            for sample in self.0.iter_mut().filter_map(Iterator::next) {
                sum = [sum[0] + sample[0], sum[1] + sample[1]];
            }
            // Several at once must not be louder than the speakers can take.
            for side in sum {
                bytes.extend(side.clamp(-1.0, 1.0).to_le_bytes());
            }
        }
        self.0.retain(|sound| sound.len() > 0);
        bytes
    }
}

/// A connection with a stream on it.
struct Server {
    socket: BufReader<UnixStream>,
    version: u16,
    channel: u32,
    /// Bytes the server has asked for already.
    wanted: usize,
}

impl Server {
    fn connect() -> Result<Self> {
        let path = pulseaudio::socket_path_from_env().context("there is no sound server")?;
        let socket = UnixStream::connect(&path)
            .with_context(|| format!("cannot reach the sound server at {}", path.display()))?;
        socket.set_read_timeout(Some(PATIENCE))?;
        socket.set_write_timeout(Some(PATIENCE))?;
        let mut server = Self {
            socket: BufReader::new(socket),
            version: protocol::MAX_VERSION,
            channel: 0,
            wanted: 0,
        };

        // Without a cookie the server goes by the user, but still wants the bytes.
        let cookie = pulseaudio::cookie_path_from_env()
            .and_then(|path| std::fs::read(path).ok())
            .filter(|cookie| cookie.len() == COOKIE_LENGTH)
            .unwrap_or_else(|| vec![0; COOKIE_LENGTH]);
        let auth = protocol::AuthParams {
            version: server.version,
            supports_shm: false,
            supports_memfd: false,
            cookie,
        };
        let reply: protocol::AuthReply =
            (server.ask(Command::Auth(auth))).context("the sound server does not let aura in")?;
        server.version = server.version.min(reply.version);

        let mut props = Props::new();
        props.set(Prop::ApplicationName, c"aura");
        let _: protocol::SetClientNameReply = server.ask(Command::SetClientName(props))?;

        let bytes = |ms: u32| RATE * ms / 1000 * FRAME as u32;
        let mut props = Props::new();
        props.set(Prop::MediaName, c"Impacts");
        props.set(Prop::MediaRole, c"event");
        let stream = protocol::PlaybackStreamParams {
            sample_spec: protocol::SampleSpec {
                format: protocol::SampleFormat::Float32Le,
                channels: CHANNELS as u8,
                sample_rate: RATE,
            },
            channel_map: protocol::ChannelMap::stereo(),
            sink_name: Some(protocol::DEFAULT_SINK.to_owned()),
            buffer_attr: protocol::stream::BufferAttr {
                target_length: bytes(AHEAD),
                minimum_request_length: bytes(PORTION),
                ..Default::default()
            },
            flags: protocol::stream::StreamFlags {
                adjust_latency: true,
                ..Default::default()
            },
            props,
            ..Default::default()
        };
        let reply: protocol::CreatePlaybackStreamReply = (server
            .ask(Command::CreatePlaybackStream(stream)))
        .context("the sound server does not play anything")?;
        server.channel = reply.channel;
        server.wanted = reply.requested_bytes as usize;
        Ok(server)
    }

    fn ask<T: protocol::CommandReply>(&mut self, command: Command) -> Result<T> {
        protocol::write_command_message(self.socket.get_mut(), 0, &command, self.version)?;
        let (_, reply) = protocol::read_reply_message(&mut self.socket, self.version)?;
        Ok(reply)
    }

    /// Waits until the server wants more, and returns how many bytes.
    fn wait(&mut self) -> Result<usize> {
        while self.wanted < FRAME {
            let message = protocol::read_descriptor(&mut self.socket)?;
            ensure!(message.length < 1 << 20, "the sound server talks nonsense");
            let mut payload = vec![0; message.length as usize];
            self.socket.read_exact(&mut payload)?;
            match Command::read_tag_prefixed(&mut payload.as_slice(), self.version) {
                Ok((_, Command::Request(request))) => self.wanted += request.length as usize,
                Ok((_, Command::PlaybackStreamKilled(_))) => {
                    anyhow::bail!("the sound server has ended the stream")
                }
                // Nothing else matters here, whether it can be read or not.
                _ => {}
            }
        }
        Ok(self.wanted)
    }

    fn write(&mut self, samples: &[u8]) -> Result<()> {
        let mut message = Vec::with_capacity(protocol::DESCRIPTOR_SIZE + samples.len());
        protocol::write_memblock(&mut message, self.channel, samples, 0)?;
        self.socket.get_mut().write_all(&message)?;
        self.wanted = self.wanted.saturating_sub(samples.len());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::vec2;

    #[test]
    fn sounds_are_mixed_until_they_are_over_and_late_ones_are_left_out() {
        let style = config::Sound::default();
        let knock = Knock {
            speed: 4_000.0,
            size: vec2(0.5, 0.5),
            aspect: 1.6,
            place: 0.5,
        };
        let since = Instant::now();
        let mut mix = Mix::default();
        mix.add(Order::StandBy);
        assert!(mix.is_empty());
        assert_eq!(mix.take(10), [0; 10 * FRAME]);

        mix.add(Order::Play(knock, style.clone(), since));
        mix.add(Order::Play(knock, style.clone(), since));
        assert_eq!(mix.take(480).len(), 480 * FRAME);
        assert!(!mix.is_empty());
        mix.take(2 * RATE as usize);
        assert!(mix.is_empty());

        let long_ago = since.checked_sub(TOO_LATE * 2).unwrap();
        mix.add(Order::Play(knock, style, long_ago));
        assert!(mix.is_empty());
    }
}
