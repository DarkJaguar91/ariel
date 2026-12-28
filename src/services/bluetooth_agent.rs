//! BlueZ pairing agent (`org.bluez.Agent1`). BlueZ asks it to confirm
//! pairings, show codes, or collect a PIN. Without one, BlueZ refuses most
//! pairings, including "just works" mice that use LE Secure Connections.
//!
//! Policy:
//! - A device we started pairing from the panel ([`set_pairing`]) and that
//!   only asks for authorization ("just works") is accepted without asking:
//!   the click on it was the consent.
//! - Anything that needs a person (compare a code, type a PIN) becomes a
//!   [`Prompt`] for the Bluetooth page, answered with [`answer`].
//! - With no page open to ask, requests are refused.

use super::bluetooth::conn;
use super::dbus;
use iced::futures::Stream;
use iced::futures::channel::mpsc::{UnboundedSender, unbounded};
use std::sync::Mutex;
use std::time::Duration;
use tokio::sync::oneshot;
use zbus::OwnedObjectPath;

const PATH: &str = "/org/ariel/bluetooth_agent";
/// Can show a code and accept a typed one, so every pairing method works.
const CAPABILITY: &str = "KeyboardDisplay";
/// BlueZ gives up after about this long anyway.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Prompt {
    /// Does `passkey` match what the device shows?
    Confirm { name: String, passkey: u32 },
    /// Device wants to pair, and we didn't start it.
    Authorize { name: String },
    /// Type the PIN or passkey shown on (or chosen for) the device.
    Enter { name: String, numeric: bool },
    /// Type `code` on the device.
    Show { name: String, code: String },
}

#[derive(Debug, Clone)]
pub enum Answer {
    Accept,
    Reject,
    Text(String),
}

/// Channel to the Bluetooth page while it's open.
static UI: Mutex<Option<UnboundedSender<Option<Prompt>>>> = Mutex::new(None);
/// Reply for the request being asked right now.
static PENDING: Mutex<Option<oneshot::Sender<Answer>>> = Mutex::new(None);
/// Device the panel is pairing.
static PAIRING: Mutex<Option<String>> = Mutex::new(None);

pub fn set_pairing(device: Option<String>) {
    *PAIRING.lock().unwrap() = device;
}

fn ours(device: &OwnedObjectPath) -> bool {
    PAIRING.lock().unwrap().as_deref() == Some(device.as_str())
}

/// Answer the current prompt.
pub fn answer(a: Answer) {
    if let Some(tx) = PENDING.lock().unwrap().take() {
        let _ = tx.send(a);
    }
}

/// Prompts for the Bluetooth page; `None` clears the prompt. Only one page
/// listens at a time.
pub fn prompts() -> impl Stream<Item = Option<Prompt>> {
    let (tx, rx) = unbounded();
    *UI.lock().unwrap() = Some(tx);
    rx
}

fn show(prompt: Option<Prompt>) -> bool {
    let mut ui = UI.lock().unwrap();
    match ui.as_ref() {
        Some(tx) if tx.unbounded_send(prompt).is_ok() => true,
        _ => {
            *ui = None;
            false
        }
    }
}

#[derive(zbus::DBusError, Debug)]
#[zbus(prefix = "org.bluez.Error")]
pub enum AgentError {
    #[zbus(error)]
    ZBus(zbus::Error),
    Rejected(String),
    Canceled(String),
}

fn rejected() -> AgentError {
    AgentError::Rejected("rejected".into())
}

/// Show `prompt` and wait for the answer.
async fn ask(prompt: Prompt) -> Result<Answer, AgentError> {
    let (tx, rx) = oneshot::channel();
    *PENDING.lock().unwrap() = Some(tx);
    if !show(Some(prompt)) {
        PENDING.lock().unwrap().take();
        return Err(rejected());
    }
    let result = tokio::time::timeout(ANSWER_TIMEOUT, rx).await;
    show(None);
    match result {
        Ok(Ok(Answer::Reject)) => Err(rejected()),
        Ok(Ok(a)) => Ok(a),
        // Sender dropped by `cancel`, or timed out.
        _ => Err(AgentError::Canceled("canceled".into())),
    }
}

async fn name(device: &OwnedObjectPath) -> String {
    let Ok(c) = conn().await else { return String::new() };
    dbus::get_all(c, "org.bluez", device.as_str(), "org.bluez.Device1")
        .await
        .ok()
        .and_then(|p| p.get::<String>("Alias"))
        .unwrap_or_else(|| device.as_str().rsplit('/').next().unwrap_or_default().to_owned())
}

async fn known(device: &OwnedObjectPath) -> bool {
    let Ok(c) = conn().await else { return false };
    dbus::get_all(c, "org.bluez", device.as_str(), "org.bluez.Device1")
        .await
        .ok()
        .is_some_and(|p| p.get::<bool>("Paired") == Some(true) || p.get::<bool>("Trusted") == Some(true))
}

struct Agent;

#[zbus::interface(name = "org.bluez.Agent1")]
impl Agent {
    async fn release(&self) {}

    async fn request_pin_code(&self, device: OwnedObjectPath) -> Result<String, AgentError> {
        match ask(Prompt::Enter {
            name: name(&device).await,
            numeric: false,
        })
        .await?
        {
            Answer::Text(pin) if !pin.is_empty() => Ok(pin),
            _ => Err(rejected()),
        }
    }

    async fn display_pin_code(&self, device: OwnedObjectPath, pincode: String) -> Result<(), AgentError> {
        show(Some(Prompt::Show {
            name: name(&device).await,
            code: pincode,
        }));
        Ok(())
    }

    async fn request_passkey(&self, device: OwnedObjectPath) -> Result<u32, AgentError> {
        match ask(Prompt::Enter {
            name: name(&device).await,
            numeric: true,
        })
        .await?
        {
            Answer::Text(t) => t.trim().parse().map_err(|_| rejected()),
            _ => Err(rejected()),
        }
    }

    async fn display_passkey(&self, device: OwnedObjectPath, passkey: u32, _entered: u16) {
        show(Some(Prompt::Show {
            name: name(&device).await,
            code: format!("{passkey:06}"),
        }));
    }

    async fn request_confirmation(&self, device: OwnedObjectPath, passkey: u32) -> Result<(), AgentError> {
        match ask(Prompt::Confirm {
            name: name(&device).await,
            passkey,
        })
        .await?
        {
            Answer::Accept => Ok(()),
            _ => Err(rejected()),
        }
    }

    async fn request_authorization(&self, device: OwnedObjectPath) -> Result<(), AgentError> {
        if ours(&device) {
            return Ok(());
        }
        match ask(Prompt::Authorize {
            name: name(&device).await,
        })
        .await?
        {
            Answer::Accept => Ok(()),
            _ => Err(rejected()),
        }
    }

    async fn authorize_service(&self, device: OwnedObjectPath, _uuid: String) -> Result<(), AgentError> {
        if ours(&device) || known(&device).await {
            Ok(())
        } else {
            Err(rejected())
        }
    }

    async fn cancel(&self) {
        PENDING.lock().unwrap().take();
        show(None);
    }
}

/// Serve the agent and register it as BlueZ's default. Safe to call
/// repeatedly (bluetoothd may have restarted and forgotten it).
pub async fn register() -> Result<(), String> {
    let c = conn().await?;
    c.object_server().at(PATH, Agent).await.map_err(|e| e.to_string())?;
    let path = OwnedObjectPath::try_from(PATH).map_err(|e| e.to_string())?;
    let manager = |method: &'static str, body| {
        let path = path.clone();
        async move {
            match body {
                true => {
                    c.call_method(
                        Some("org.bluez"),
                        "/org/bluez",
                        Some("org.bluez.AgentManager1"),
                        method,
                        &(path, CAPABILITY),
                    )
                    .await
                }
                false => {
                    c.call_method(
                        Some("org.bluez"),
                        "/org/bluez",
                        Some("org.bluez.AgentManager1"),
                        method,
                        &(path,),
                    )
                    .await
                }
            }
        }
    };
    match manager("RegisterAgent", true).await {
        Ok(_) => {}
        Err(e) if e.to_string().contains("AlreadyExists") => {}
        Err(e) => return Err(format!("registering pairing agent: {e}")),
    }
    manager("RequestDefaultAgent", false)
        .await
        .map(|_| ())
        .map_err(|e| format!("registering pairing agent: {e}"))
}
