//! A minimal MQTT 3.1.1 broker for tests and `examples/fake_infra`.
//!
//! It speaks just enough of the protocol for a real paho client: CONNECT,
//! SUBSCRIBE, PUBLISH (QoS 0 and 1), PINGREQ and DISCONNECT. Retained
//! messages are written in the same TCP segment as the SUBACK, which is what
//! a busy real broker does and what a client that starts consuming too late
//! loses.
#![allow(dead_code)]

use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

/// How long [`Broker::published_at_least`] waits for the messages.
const PUBLISH_WAIT: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Published {
    pub topic: String,
    pub payload: String,
    pub retain: bool,
}

#[derive(Clone, Default)]
pub struct Config {
    /// Delivered to every matching subscription.
    pub retained: Vec<(String, String)>,
    /// Close the connection right after answering the first SUBSCRIBE.
    pub drop_after_subscribe: bool,
    /// Answer SUBSCRIBE with the failure return code 0x80.
    pub refuse_subscribe: bool,
}

pub struct Broker {
    pub url: String,
    published: Arc<Mutex<Vec<Published>>>,
    subscribed: Arc<Mutex<Vec<String>>>,
}

impl Broker {
    pub fn start(config: Config) -> Self {
        Self::bind("127.0.0.1:0", config)
    }

    pub fn bind(address: &str, config: Config) -> Self {
        let listener = TcpListener::bind(address).unwrap();
        let url = format!("tcp://{}", listener.local_addr().unwrap());
        let published = Arc::new(Mutex::new(Vec::new()));
        let subscribed = Arc::new(Mutex::new(Vec::new()));
        let retained = Arc::new(Mutex::new(config.retained.clone()));
        let (publishes, subscriptions) = (published.clone(), subscribed.clone());
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let config = config.clone();
                let (publishes, subscriptions, retained) =
                    (publishes.clone(), subscriptions.clone(), retained.clone());
                thread::spawn(move || {
                    let _ = serve(stream, &config, &publishes, &subscriptions, &retained);
                });
            }
        });
        Self {
            url,
            published,
            subscribed,
        }
    }

    /// Everything clients have published so far.
    ///
    /// A QoS 0 publish is not acknowledged: the client is done once the
    /// packet is written, which can be before the thread serving it here has
    /// read it. Use [`Self::published_at_least`] to assert on a publish.
    pub fn published(&self) -> Vec<Published> {
        self.published.lock().unwrap().clone()
    }

    /// Everything clients have published, once that is at least `count`
    /// messages or [`PUBLISH_WAIT`] has passed.
    pub fn published_at_least(&self, count: usize) -> Vec<Published> {
        let deadline = Instant::now() + PUBLISH_WAIT;
        loop {
            let published = self.published();
            if published.len() >= count || Instant::now() >= deadline {
                return published;
            }
            thread::sleep(Duration::from_millis(5));
        }
    }

    /// Every topic filter clients have subscribed to so far.
    pub fn subscribed(&self) -> Vec<String> {
        self.subscribed.lock().unwrap().clone()
    }
}

fn serve(
    mut stream: TcpStream,
    config: &Config,
    published: &Mutex<Vec<Published>>,
    subscribed: &Mutex<Vec<String>>,
    retained: &Mutex<Vec<(String, String)>>,
) -> std::io::Result<()> {
    loop {
        let mut header = [0u8; 1];
        stream.read_exact(&mut header)?;
        let mut length = 0usize;
        for shift in (0..28).step_by(7) {
            let mut byte = [0u8; 1];
            stream.read_exact(&mut byte)?;
            length |= usize::from(byte[0] & 0x7f) << shift;
            if byte[0] & 0x80 == 0 {
                break;
            }
        }
        let mut body = vec![0u8; length];
        stream.read_exact(&mut body)?;
        match header[0] >> 4 {
            // CONNECT -> CONNACK, accepted, no session present.
            1 => stream.write_all(&[0x20, 2, 0, 0])?,
            // PUBLISH
            3 => {
                let qos = (header[0] >> 1) & 3;
                let (topic, mut rest) = string(&body);
                if qos > 0 {
                    stream.write_all(&[0x40, 2, rest[0], rest[1]])?;
                    rest = &rest[2..];
                }
                let message = Published {
                    topic,
                    payload: String::from_utf8_lossy(rest).into_owned(),
                    retain: header[0] & 1 == 1,
                };
                if message.retain {
                    let mut retained = retained.lock().unwrap();
                    retained.retain(|(topic, _)| *topic != message.topic);
                    if !message.payload.is_empty() {
                        retained.push((message.topic.clone(), message.payload.clone()));
                    }
                }
                published.lock().unwrap().push(message);
            }
            // SUBSCRIBE -> SUBACK plus retained messages in one write.
            8 => {
                let mut rest = &body[2..];
                let mut filters = Vec::new();
                while !rest.is_empty() {
                    let (filter, tail) = string(rest);
                    filters.push(filter);
                    rest = &tail[1..];
                }
                let mut reply = vec![0x90, 2 + filters.len() as u8, body[0], body[1]];
                reply.extend(filters.iter().map(
                    |_| {
                        if config.refuse_subscribe { 0x80 } else { 0 }
                    },
                ));
                if !config.refuse_subscribe {
                    for (topic, payload) in retained.lock().unwrap().iter() {
                        if filters.iter().any(|filter| matches(filter, topic)) {
                            reply.extend(publish_packet(topic, payload, true));
                        }
                    }
                }
                subscribed.lock().unwrap().extend(filters);
                stream.write_all(&reply)?;
                if config.drop_after_subscribe {
                    return Ok(());
                }
            }
            // UNSUBSCRIBE -> UNSUBACK
            10 => stream.write_all(&[0xb0, 2, body[0], body[1]])?,
            // PINGREQ -> PINGRESP
            12 => stream.write_all(&[0xd0, 0])?,
            // DISCONNECT
            14 => return Ok(()),
            _ => {}
        }
    }
}

fn string(bytes: &[u8]) -> (String, &[u8]) {
    let length = usize::from(bytes[0]) << 8 | usize::from(bytes[1]);
    (
        String::from_utf8_lossy(&bytes[2..2 + length]).into_owned(),
        &bytes[2 + length..],
    )
}

fn publish_packet(topic: &str, payload: &str, retain: bool) -> Vec<u8> {
    let mut body = vec![(topic.len() >> 8) as u8, topic.len() as u8];
    body.extend(topic.as_bytes());
    body.extend(payload.as_bytes());
    let mut packet = vec![0x30 | u8::from(retain)];
    let mut length = body.len();
    loop {
        let byte = (length % 128) as u8;
        length /= 128;
        packet.push(if length > 0 { byte | 0x80 } else { byte });
        if length == 0 {
            break;
        }
    }
    packet.extend(body);
    packet
}

fn matches(filter: &str, topic: &str) -> bool {
    let mut topic = topic.split('/');
    for part in filter.split('/') {
        match (part, topic.next()) {
            ("#", _) => return true,
            ("+", Some(_)) => {}
            (part, Some(level)) if part == level => {}
            _ => return false,
        }
    }
    topic.next().is_none()
}
