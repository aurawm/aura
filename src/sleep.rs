//! What logind has to say: that the computer goes to sleep, or that the screen is to be
//! locked ([ADR-0010](../docs/adr/0010-the-computer-sleeps-behind-the-lock.md)).
//!
//! Whoever wakes a computer up should not find an open session. So aura asks logind to be
//! told before it falls asleep, and to wait until nothing of the session can be seen any
//! more. logind only does that for some seconds, usually five.

use std::os::fd::OwnedFd;
use std::thread;

use anyhow::{Context, Error, Result, bail};
use gio::glib::variant::{Handle, ObjectPath};
use gio::glib::{MainContext, MainLoop, Variant};
use gio::prelude::*;
use gio::{
    BusType, Cancellable, DBusCallFlags, DBusConnection, DBusConnectionFlags, DBusMessage,
    DBusMessageFlags, DBusSendMessageFlags, DBusSignalFlags, UnixFDList,
};
use smithay::reexports::calloop::channel::{self, Sender};
use tracing::{info, warn};

use crate::config::Action;
use crate::state::Aura;

const LOGIND: &str = "org.freedesktop.login1";
const PATH: &str = "/org/freedesktop/login1";
const MANAGER: &str = "org.freedesktop.login1.Manager";
const SESSION: &str = "org.freedesktop.login1.Session";
/// How long logind may take for an answer, in ms.
const PATIENCE: i32 = 5000;

#[derive(Default)]
pub struct Sleep {
    /// The computer does not fall asleep before this is dropped, or logind loses patience.
    delay: Option<OwnedFd>,
    /// Whether it wants to, and only waits for the screen to be locked.
    is_near: bool,
    session: Option<Session>,
    /// Whether logind has heard that the screen is locked.
    is_known_as_locked: bool,
}

/// The session aura runs in, and how to reach it.
struct Session {
    bus: DBusConnection,
    path: String,
}

impl Session {
    /// Has logind tell everybody who asks. Does not wait for it.
    fn hint(&self, is_locked: bool) -> Result<()> {
        let hint =
            DBusMessage::new_method_call(Some(LOGIND), &self.path, Some(SESSION), "SetLockedHint");
        hint.set_body(&(is_locked,).to_variant());
        hint.set_flags(DBusMessageFlags::NO_REPLY_EXPECTED);
        (self.bus).send_message(&hint, DBusSendMessageFlags::NONE)?;
        Ok(())
    }
}

/// What the thread that listens to logind passes on.
enum News {
    /// The computer is awake, still or again. The next time it wants to sleep, it waits for
    /// this.
    Awake(Option<OwnedFd>),
    FallsAsleep,
    Session(Session),
    /// Somebody has run `loginctl lock-session`, or something that does the same.
    LockUp,
}

/// Starts to listen to logind. If there is none, everything else works all the same.
pub fn listen(state: &mut Aura) -> Result<()> {
    let (sender, news) = channel::channel();
    (state.event_loop)
        .insert_source(news, |event, _, state| {
            if let channel::Event::Msg(news) = event {
                state.on_news(news);
            }
        })
        .map_err(|err| err.error)?;
    let thread = thread::Builder::new().name("logind".into());
    thread.spawn(move || {
        if let Err(err) = follow(&sender) {
            info!("aura does not hear when the computer goes to sleep: {err:#}");
        }
    })?;
    Ok(())
}

/// Passes on what logind says for as long as it can be reached.
fn follow(sender: &Sender<News>) -> Result<()> {
    let context = MainContext::new();
    // Signals arrive where the thread that has asked for them looks for events.
    context.with_thread_default(|| {
        let bus = connect().context("there is no system bus")?;
        let news = sender.clone();
        let _sleep = bus.subscribe_to_signal(
            Some(LOGIND),
            Some(MANAGER),
            Some("PrepareForSleep"),
            Some(PATH),
            None,
            DBusSignalFlags::NONE,
            move |signal| {
                let falls_asleep = matches!(signal.parameters.try_child_get(0), Ok(Some(true)));
                // If this fails aura is about to end.
                let _ = news.send(match falls_asleep {
                    true => News::FallsAsleep,
                    false => News::Awake(delay(signal.connection)),
                });
            },
        );
        let _ = sender.send(News::Awake(delay(&bus)));

        let news = sender.clone();
        let is_known = |session: &ObjectPath| {
            let (bus, path) = (bus.clone(), session.as_str().to_owned());
            let _ = sender.send(News::Session(Session { bus, path }));
        };
        let _lock = session(&bus)
            .inspect(is_known)
            .inspect_err(|err| info!("\"loginctl lock-session\" will not work: {err:#}"))
            .map(|session| {
                bus.subscribe_to_signal(
                    Some(LOGIND),
                    Some(SESSION),
                    Some("Lock"),
                    Some(session.as_str()),
                    None,
                    DBusSignalFlags::NONE,
                    move |_| {
                        let _ = news.send(News::LockUp);
                    },
                )
            });

        let events = MainLoop::new(Some(&context), false);
        let end = events.clone();
        bus.connect_closed(move |_, _, _| end.quit());
        events.run();
        bail!("the system bus is gone")
    })?
}

/// The connection that gio offers to all parts of a program would end aura together with the
/// bus, so this makes another one.
fn connect() -> Result<DBusConnection> {
    let address = gio::dbus_address_get_for_bus_sync(BusType::System, Cancellable::NONE)?;
    let flags =
        DBusConnectionFlags::AUTHENTICATION_CLIENT | DBusConnectionFlags::MESSAGE_BUS_CONNECTION;
    DBusConnection::for_address_sync(&address, flags, None, Cancellable::NONE).map_err(Error::from)
}

fn ask(
    bus: &DBusConnection,
    method: &str,
    question: &Variant,
) -> Result<(Variant, Option<UnixFDList>)> {
    bus.call_with_unix_fd_list_sync(
        Some(LOGIND),
        PATH,
        MANAGER,
        method,
        Some(question),
        None,
        DBusCallFlags::NONE,
        PATIENCE,
        UnixFDList::NONE,
        Cancellable::NONE,
    )
    .with_context(|| format!("logind does not answer to {method}"))
}

/// The session aura runs in. Others may be locked as well.
fn session(bus: &DBusConnection) -> Result<ObjectPath> {
    let (answer, _) = ask(bus, "GetSession", &("auto",).to_variant())?;
    let session = answer.try_child_get(0)?;
    session.context("logind has named no session")
}

/// Has the computer wait the next time it wants to sleep, for as long as this is kept.
fn delay(bus: &DBusConnection) -> Option<OwnedFd> {
    let question = ("sleep", "aura", "Locks the screen", "delay").to_variant();
    let delay = || {
        let (answer, files) = ask(bus, "Inhibit", &question)?;
        let Handle(index) = answer.try_child_get(0)?.context("there is no handle")?;
        let file = files.context("there is no file")?.get(index)?;
        Ok::<_, Error>(file)
    };
    delay()
        .inspect_err(|err| warn!("the computer may sleep before the screen is locked: {err:#}"))
        .ok()
}

impl Aura {
    fn on_news(&mut self, news: News) {
        match news {
            News::FallsAsleep => {
                info!("the computer goes to sleep");
                self.sleep.is_near = self.config.idle.lock_before_sleep && self.lock_up();
                if !self.sleep.is_near {
                    self.sleep.delay = None;
                }
            }
            News::Awake(delay) => {
                self.sleep.delay = delay;
                if std::mem::take(&mut self.sleep.is_near) && !self.is_hidden() {
                    self.remark(
                        "The screen was not locked\nThe computer went to sleep before the \
                         \"locker\" of the configuration was ready."
                            .into(),
                    );
                }
                // Nobody wakes a computer up to look at dark screens.
                self.on_touch();
            }
            News::LockUp => {
                self.lock_up();
            }
            News::Session(session) => self.sleep.session = Some(session),
        }
    }

    /// Runs after every batch of events, and lets the computer sleep as soon as nothing of the
    /// session can be seen any more.
    pub fn check_sleep(&mut self) {
        let is_hidden = self.is_hidden();
        if let Some(session) = &self.sleep.session
            && self.sleep.is_known_as_locked != is_hidden
        {
            self.sleep.is_known_as_locked = is_hidden;
            if let Err(err) = session.hint(is_hidden) {
                info!("logind does not hear whether the screen is locked: {err}");
            }
        }
        if self.sleep.is_near && is_hidden {
            self.sleep.is_near = false;
            self.sleep.delay = None;
        }
    }

    /// Has the screen locked unless it is, and says whether it is or may soon be.
    fn lock_up(&mut self) -> bool {
        !self.is_allowed(&Action::Lock, None) || self.start_locker()
    }

    /// Whether the screen is locked, and every monitor has gone along with it.
    fn is_hidden(&self) -> bool {
        self.lock.is_some() && !self.backend.shows_session()
    }
}
