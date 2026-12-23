//! Carries messages between players over the internet.
//!
//! The host makes up a short code, and both sides work out the host's address from it. The iroh
//! library then connects them directly if their routers allow it, and through a public relay if
//! they don't. Everything is encrypted between the two ends either way.

use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc::{Receiver, Sender, channel},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

use iroh::{
    Endpoint, EndpointAddr, RelayMode, SecretKey,
    endpoint::{Connection, RecvStream, presets},
};
use tokio::{
    sync::{
        mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
        watch,
    },
    time::timeout,
};

/// Names the game to iroh. The version of the messages is checked later, so that players can be
/// told about it, and this never has to change.
const ALPN: &[u8] = b"voxel-rust/party";
/// Letters in a code. Those that look too much like others are left out.
const LETTERS: &[u8; 26] = b"ACDEFHJKMNPQRTUWXY23456789";
pub const CODE_LENGTH: usize = 12;

/// How long to wait for the internet, for the other side, and for saying goodbye.
const ONLINE_TIME: Duration = Duration::from_secs(20);
const CONNECT_TIME: Duration = Duration::from_secs(30);
const RETRY_TIME: Duration = Duration::from_secs(2);
const GOODBYE_TIME: Duration = Duration::from_millis(1500);

/// Longest messages worth reading, in bytes. Only the host sends whole worlds.
const MOST_FROM_GUEST: usize = 64 << 10;
const MOST_FROM_HOST: usize = 256 << 20;
const MOST_LOOSE: usize = 1 << 20;
/// Bytes that may wait for a slow player before giving up on them.
const MOST_QUEUED: usize = 300 << 20;

/// First byte of a stream: either every message that has to arrive in order, or a single one that
/// is only worth something while it's fresh.
const ORDERLY: u8 = 0;
const LOOSE: u8 = 1;

/// A number for someone on the other end. For a guest, that's always the host.
pub type PeerId = u32;
pub const HOST: PeerId = 0;

pub enum Event {
    /// Others can join with this code from now on.
    Ready {
        code: String,
        #[cfg(test)]
        address: EndpointAddr,
    },
    /// It didn't work, and nothing else will happen.
    Failed(&'static str),
    Opened(PeerId),
    Message(PeerId, Vec<u8>),
    Closed(PeerId),
}

enum Command {
    Orderly(PeerId, Arc<[u8]>),
    Loose(PeerId, Vec<u8>),
    HangUp(PeerId),
}

/// The line to everyone else. Dropping it hangs up.
pub struct Link {
    commands: Option<UnboundedSender<Command>>,
    events: Receiver<Event>,
    thread: Option<JoinHandle<()>>,
}

impl Link {
    /// Waits for others to join.
    pub fn host() -> Self {
        Self::start(|commands, events| host(new_code(), false, commands, events))
    }

    /// Looks for the host with a code that has been tidied up.
    pub fn join(code: &str) -> Self {
        let address = EndpointAddr::from(key_of(code).public());
        Self::start(move |commands, events| join(address, false, commands, events))
    }

    fn start<F: Future<Output = ()>>(
        work: impl FnOnce(UnboundedReceiver<Command>, Sender<Event>) -> F + Send + 'static,
    ) -> Self {
        let (commands, inbox) = unbounded_channel();
        let (outbox, events) = channel();
        let failed = outbox.clone();
        let run = move || match tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        {
            Ok(runtime) => {
                runtime.block_on(work(inbox, outbox));
                runtime.shutdown_background();
            }
            Err(error) => {
                eprintln!("could not start networking: {error}");
                let _ = outbox.send(Event::Failed("NETWORKING DOESN'T WORK HERE"));
            }
        };
        let thread = std::thread::Builder::new().name("network".into()).spawn(run);
        if let Err(error) = &thread {
            eprintln!("could not start networking: {error}");
            let _ = failed.send(Event::Failed("NETWORKING DOESN'T WORK HERE"));
        }
        Self {
            commands: Some(commands),
            events,
            thread: thread.ok(),
        }
    }

    /// The next thing that happened, if anything did.
    pub fn poll(&self) -> Option<Event> {
        self.events.try_recv().ok()
    }

    fn command(&self, command: Command) {
        // Once the line is dead, an event has already told about it.
        if let Some(commands) = &self.commands {
            let _ = commands.send(command);
        }
    }

    /// Sends something that arrives for certain, and in order.
    pub fn send(&self, to: PeerId, message: Arc<[u8]>) {
        self.command(Command::Orderly(to, message));
    }

    /// Sends something that's replaced by the next one if the line is slow.
    pub fn send_loose(&self, to: PeerId, message: Vec<u8>) {
        self.command(Command::Loose(to, message));
    }

    /// Ends a connection, after everything on its way has arrived.
    pub fn hang_up(&self, peer: PeerId) {
        self.command(Command::HangUp(peer));
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.commands = None;
        // Give it a moment to say goodbye, or the others would wait for a while.
        let start = Instant::now();
        while let Some(thread) = &self.thread
            && !thread.is_finished()
            && start.elapsed() < GOODBYE_TIME
        {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

/// A code that nobody can guess.
fn new_code() -> String {
    let mut code = String::new();
    while code.len() < CODE_LENGTH {
        // New keys come from the system's source of secure random numbers.
        for byte in SecretKey::generate().to_bytes() {
            // Leaving out the highest numbers makes every letter equally likely.
            if byte < 234 && code.len() < CODE_LENGTH {
                code.push(LETTERS[byte as usize % LETTERS.len()] as char);
            }
        }
    }
    code
}

/// Makes a code that someone typed as it should be, or gives nothing if it can't be one.
pub fn tidy_code(text: &str) -> Option<String> {
    let letters = text.chars().filter(|letter| letter.is_alphanumeric());
    let code: String = letters.map(|letter| letter.to_ascii_uppercase()).collect();
    let is_good = code.len() == CODE_LENGTH && code.bytes().all(|byte| LETTERS.contains(&byte));
    is_good.then_some(code)
}

/// Splits a code into groups, which are easier to read.
pub fn spaced_code(code: &str) -> String {
    let letters: Vec<char> = code.chars().collect();
    let groups: Vec<String> = letters.chunks(4).map(|group| group.iter().collect()).collect();
    groups.join("-")
}

fn key_of(code: &str) -> SecretKey {
    SecretKey::from_bytes(&blake3::derive_key("voxel-rust party code", code.as_bytes()))
}

/// Opens this side's end. A local one can only be reached from this computer, for tests.
async fn open(key: SecretKey, is_local: bool, events: &Sender<Event>) -> Option<Endpoint> {
    let builder = if is_local {
        Endpoint::builder(presets::Minimal).relay_mode(RelayMode::Disabled)
    } else {
        Endpoint::builder(presets::N0)
    };
    match builder.secret_key(key).alpns(vec![ALPN.to_vec()]).bind().await {
        Ok(endpoint) => Some(endpoint),
        Err(error) => {
            eprintln!("could not open the network: {error}");
            let _ = events.send(Event::Failed("THE NETWORK CAN'T BE USED"));
            None
        }
    }
}

async fn host(
    code: String,
    is_local: bool,
    mut commands: UnboundedReceiver<Command>,
    events: Sender<Event>,
) {
    let Some(endpoint) = open(key_of(&code), is_local, &events).await else {
        return;
    };
    if !is_local && timeout(ONLINE_TIME, endpoint.online()).await.is_err() {
        let _ = events.send(Event::Failed("THERE'S NO INTERNET CONNECTION"));
        let _ = timeout(GOODBYE_TIME, endpoint.close()).await;
        return;
    }
    let _ = events.send(Event::Ready {
        code,
        #[cfg(test)]
        address: endpoint.addr(),
    });

    let mut outboxes: HashMap<PeerId, Outbox> = HashMap::new();
    let mut last_id = HOST;
    loop {
        tokio::select! {
            incoming = endpoint.accept() => {
                let Some(incoming) = incoming else {
                    break;
                };
                last_id += 1;
                let (id, events) = (last_id, events.clone());
                let (outbox, inbox) = mailbox();
                outboxes.retain(|_, outbox| !outbox.orderly.is_closed());
                outboxes.insert(id, outbox);
                tokio::spawn(async move {
                    if let Ok(accepting) = incoming.accept()
                        && let Ok(connection) = accepting.await
                    {
                        serve(connection, id, events, inbox, MOST_FROM_GUEST).await;
                    }
                });
            }
            command = commands.recv() => match command {
                Some(command) => deliver(&mut outboxes, command),
                None => break,
            }
        }
    }
    let _ = timeout(GOODBYE_TIME, endpoint.close()).await;
}

async fn join(
    address: EndpointAddr,
    is_local: bool,
    mut commands: UnboundedReceiver<Command>,
    events: Sender<Event>,
) {
    let Some(endpoint) = open(SecretKey::generate(), is_local, &events).await else {
        return;
    };
    let connecting = async {
        loop {
            match endpoint.connect(address.clone(), ALPN).await {
                Ok(connection) => return connection,
                // The host may only just have started, so it isn't listed everywhere yet.
                Err(error) => eprintln!("no connection yet: {error}"),
            }
            tokio::time::sleep(RETRY_TIME).await;
        }
    };
    let connection = tokio::select! {
        connection = timeout(CONNECT_TIME, connecting) => connection.ok(),
        // Nobody sends anything before the connection is there, so this means giving up.
        _ = commands.recv() => {
            let _ = timeout(GOODBYE_TIME, endpoint.close()).await;
            return;
        }
    };
    match connection {
        Some(connection) => {
            let (outbox, inbox) = mailbox();
            let mut outboxes = HashMap::from([(HOST, outbox)]);
            tokio::spawn(serve(connection, HOST, events, inbox, MOST_FROM_HOST));
            while let Some(command) = commands.recv().await {
                deliver(&mut outboxes, command);
            }
        }
        None => {
            let _ = events.send(Event::Failed("NOBODY IS HOSTING WITH THAT CODE"));
        }
    }
    let _ = timeout(GOODBYE_TIME, endpoint.close()).await;
}

/// Where messages for one player wait to be sent.
struct Outbox {
    orderly: UnboundedSender<Arc<[u8]>>,
    /// Only ever holds the latest.
    loose: watch::Sender<Vec<u8>>,
    /// Bytes waiting in the first one.
    queued: Arc<AtomicUsize>,
}

struct Inbox {
    orderly: UnboundedReceiver<Arc<[u8]>>,
    loose: watch::Receiver<Vec<u8>>,
    queued: Arc<AtomicUsize>,
}

fn mailbox() -> (Outbox, Inbox) {
    let (orderly, orderly_inbox) = unbounded_channel();
    let (loose, loose_inbox) = watch::channel(Vec::new());
    let queued = Arc::new(AtomicUsize::new(0));
    let outbox = Outbox {
        orderly,
        loose,
        queued: queued.clone(),
    };
    let inbox = Inbox {
        orderly: orderly_inbox,
        loose: loose_inbox,
        queued,
    };
    (outbox, inbox)
}

fn deliver(outboxes: &mut HashMap<PeerId, Outbox>, command: Command) {
    match command {
        Command::Orderly(peer, message) => {
            let Some(outbox) = outboxes.get(&peer) else {
                return;
            };
            let waiting = outbox.queued.fetch_add(message.len(), Ordering::Relaxed);
            if waiting + message.len() > MOST_QUEUED || outbox.orderly.send(message).is_err() {
                outboxes.remove(&peer);
            }
        }
        Command::Loose(peer, message) => {
            if let Some(outbox) = outboxes.get(&peer) {
                outbox.loose.send_replace(message);
            }
        }
        // Without its outbox, a connection sends what's left and then ends.
        Command::HangUp(peer) => {
            outboxes.remove(&peer);
        }
    }
}

/// Passes messages along until either side hangs up.
async fn serve(
    connection: Connection,
    id: PeerId,
    events: Sender<Event>,
    inbox: Inbox,
    most: usize,
) {
    let _ = events.send(Event::Opened(id));
    let Inbox {
        mut orderly,
        mut loose,
        queued,
    } = inbox;

    let reading = async {
        while let Ok(stream) = connection.accept_uni().await {
            tokio::spawn(read(stream, id, events.clone(), most));
        }
    };
    let writing = async {
        let Ok(mut stream) = connection.open_uni().await else {
            return;
        };
        if stream.write_all(&[ORDERLY]).await.is_err() {
            return;
        }
        while let Some(message) = orderly.recv().await {
            let length = (message.len() as u32).to_le_bytes();
            if stream.write_all(&length).await.is_err() || stream.write_all(&message).await.is_err()
            {
                return;
            }
            queued.fetch_sub(message.len(), Ordering::Relaxed);
        }
        let _ = stream.finish();
        // The other side hangs up once it has read everything.
        let _ = timeout(GOODBYE_TIME, connection.closed()).await;
    };
    let writing_loose = async {
        while loose.changed().await.is_ok() {
            let message = loose.borrow_and_update().clone();
            // Each gets its own stream, so a lost one doesn't hold up the next.
            let Ok(mut stream) = connection.open_uni().await else {
                break;
            };
            if stream.write_all(&[LOOSE]).await.is_ok() && stream.write_all(&message).await.is_ok() {
                let _ = stream.finish();
            }
        }
        std::future::pending::<()>().await;
    };
    tokio::select! {
        _ = reading => {}
        _ = writing => {}
        _ = writing_loose => {}
    }
    connection.close(0u32.into(), b"bye");
    let _ = events.send(Event::Closed(id));
}

/// Reads one stream to its end, or until something is wrong with it.
async fn read(mut stream: RecvStream, id: PeerId, events: Sender<Event>, most: usize) -> Option<()> {
    let mut kind = [0];
    stream.read_exact(&mut kind).await.ok()?;
    if kind == [LOOSE] {
        let message = stream.read_to_end(most.min(MOST_LOOSE)).await.ok()?;
        return events.send(Event::Message(id, message)).ok();
    }
    loop {
        let mut length = [0; 4];
        stream.read_exact(&mut length).await.ok()?;
        let length = u32::from_le_bytes(length) as usize;
        if length > most {
            return None;
        }
        let mut message = vec![0; length];
        stream.read_exact(&mut message).await.ok()?;
        events.send(Event::Message(id, message)).ok()?;
    }
}

#[cfg(test)]
impl Link {
    /// A host that can only be reached from this computer, and a guest that has just called it.
    pub fn local_pair() -> (Self, Self) {
        let host = Self::start(|commands, events| host(new_code(), true, commands, events));
        let Event::Ready { address, .. } = host.wait() else {
            panic!("the host didn't start");
        };
        let guest = Self::start(move |commands, events| join(address, true, commands, events));
        (host, guest)
    }

    pub fn wait(&self) -> Event {
        let time = CONNECT_TIME * 2;
        self.events.recv_timeout(time).expect("nothing happened")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_survive_being_typed() {
        let code = new_code();
        assert_ne!(code, new_code());
        let shown = spaced_code(&code);
        assert_eq!(shown.len(), CODE_LENGTH + 2);
        assert_eq!(tidy_code(&format!(" {} ", shown.to_lowercase())), Some(code.clone()));
        assert_eq!(tidy_code(&code[1..]), None);
        // These letters are never used.
        assert_eq!(tidy_code("OOOO-IIII-0000"), None);
        assert_eq!(key_of(&code).public(), key_of(&code).public());
    }

    fn chat(host: Link, guest: Link) {
        assert!(matches!(guest.wait(), Event::Opened(HOST)));
        let Event::Opened(id) = host.wait() else {
            panic!("nobody came");
        };
        // A whole world, followed by small things in order.
        let big: Arc<[u8]> = (0..3_000_000u32).map(|i| (i * 7) as u8).collect();
        host.send(id, big.clone());
        for i in 0..50u8 {
            host.send(id, vec![i].into());
            guest.send(HOST, vec![i, i].into());
        }
        let Event::Message(HOST, received) = guest.wait() else {
            panic!("the world got lost");
        };
        assert!(received[..] == big[..]);
        for i in 0..50 {
            assert!(matches!(guest.wait(), Event::Message(HOST, m) if m == [i]));
            assert!(matches!(host.wait(), Event::Message(from, m) if from == id && m == [i, i]));
        }
        guest.send_loose(HOST, vec![9; 5000]);
        assert!(matches!(host.wait(), Event::Message(_, m) if m == [9; 5000]));

        // Whatever was sent before hanging up still arrives.
        host.send(id, vec![1, 2, 3].into());
        host.hang_up(id);
        assert!(matches!(guest.wait(), Event::Message(HOST, m) if m == [1, 2, 3]));
        drop(guest);
        assert!(matches!(host.wait(), Event::Closed(from) if from == id));
    }

    #[test]
    fn messages_arrive() {
        let (host, guest) = Link::local_pair();
        chat(host, guest);
    }

    #[test]
    fn guests_notice_when_the_host_leaves() {
        let (host, guest) = Link::local_pair();
        assert!(matches!(guest.wait(), Event::Opened(HOST)));
        assert!(matches!(host.wait(), Event::Opened(_)));
        let start = Instant::now();
        drop(host);
        assert!(matches!(guest.wait(), Event::Closed(HOST)));
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    /// Finds the host with nothing but the code, by way of the public servers.
    #[test]
    #[ignore = "needs the internet"]
    fn a_code_is_enough_over_the_internet() {
        let clock = Instant::now();
        let host = Link::host();
        let code = match host.wait() {
            Event::Ready { code, .. } => code,
            Event::Failed(problem) => panic!("{problem}"),
            _ => panic!("something else happened"),
        };
        println!("ready after {:?}", clock.elapsed());
        let clock = Instant::now();
        let guest = Link::join(&tidy_code(&spaced_code(&code)).unwrap());
        chat(host, guest);
        println!("met and talked in {:?}", clock.elapsed());
    }
}
