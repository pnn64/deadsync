//! Requestline protocol 1 schemas, without the transport. Every websocket
//! message both ways is one JSON text frame with a `type`; unknown types and
//! fields are ignored.
use super::{QueueEntry, RequestedChart};
use deadlib_serialize::{
    json::{self, Encode, OrderedValue, ValueDecode, ValueDecodeError, Writer},
    json_decode_struct, json_decode_value_struct, json_field,
};

pub(super) const PROTOCOL: u32 = 1;

/// The ticket call's answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Ticket {
    pub ticket: String,
    pub web_socket_url: String,
    pub page_name: Option<String>,
}

json_decode_struct!(impl<'a> Ticket, "Ticket", {
    ticket: required => "ticket",
    web_socket_url: required => "webSocketUrl",
    page_name: default => "pageName",
});

pub(super) fn decode_ticket(body: &str) -> Result<Ticket, json::DecodeError> {
    json::decode_str(body)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Outgoing {
    Hello {
        protocol: u32,
    },
    Ping,
    LibraryUpload,
    LibraryUploaded {
        upload_id: String,
        hash: String,
    },
    Started {
        song_id: String,
        chart_hash: String,
    },
    /// Closing counts as the streamer closing by hand: the page stays closed
    /// until opened again. Answered with a state.
    SetOpen {
        open: bool,
    },
    /// Takes a request off the queue without playing it. Answered with a state.
    Remove {
        id: String,
    },
    /// The song finished or failed, or was quit (not restarted). A quit puts
    /// its request back in line. No reply.
    Ended {
        song_id: String,
        quit: bool,
    },
}

impl Encode for Outgoing {
    fn encode<const PRETTY: bool>(&self, writer: &mut Writer<'_, PRETTY>) {
        writer.object(|object| match self {
            Self::Hello { protocol } => {
                object.field_name(json_field!("type"), "hello");
                object.field_name(json_field!("protocol"), protocol);
            }
            Self::Ping => object.field_name(json_field!("type"), "ping"),
            Self::LibraryUpload => object.field_name(json_field!("type"), "library-upload"),
            Self::LibraryUploaded { upload_id, hash } => {
                object.field_name(json_field!("type"), "library-uploaded");
                object.field_name(json_field!("uploadId"), upload_id);
                object.field_name(json_field!("hash"), hash);
            }
            Self::Started {
                song_id,
                chart_hash,
            } => {
                object.field_name(json_field!("type"), "started");
                object.field_name(json_field!("songId"), song_id);
                object.field_name(json_field!("chartHash"), chart_hash);
            }
            Self::SetOpen { open } => {
                object.field_name(json_field!("type"), "set-open");
                object.field_name(json_field!("open"), open);
            }
            Self::Remove { id } => {
                object.field_name(json_field!("type"), "remove");
                object.field_name(json_field!("id"), id);
            }
            Self::Ended { song_id, quit } => {
                object.field_name(json_field!("type"), "ended");
                object.field_name(json_field!("songId"), song_id);
                if *quit {
                    object.field_name(json_field!("quit"), &true);
                }
            }
        });
    }
}

impl Outgoing {
    pub(super) fn to_text(&self) -> String {
        json::to_string(self)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Incoming {
    Hello(Hello),
    State(State),
    Pong,
    LibraryUpload(LibraryUpload),
    LibraryUpdated(LibraryUpdated),
    Started(Started),
    Error(ServerError),
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Hello {
    pub page_name: Option<String>,
    pub library_hash: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct State {
    pub open: bool,
    pub closed_by: Option<String>,
    /// The whole queue, first to play first.
    pub queue: Vec<QueueEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct LibraryUpload {
    pub upload_id: String,
    pub url: String,
    pub max_bytes: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct LibraryUpdated {
    pub version: Option<String>,
    pub song_count: usize,
    pub pack_count: usize,
    pub skipped: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Started {
    pub song_id: Option<String>,
    pub removed: Option<Removed>,
    pub repeat: bool,
}

/// The request that left the queue; only what the log line needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Removed {
    pub title: Option<String>,
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ServerError {
    pub code: String,
    pub message: Option<String>,
    pub reason: Option<String>,
    /// Which message a `refused` error is about.
    pub for_type: Option<String>,
    pub upload_id: Option<String>,
}

json_decode_value_struct!(Hello, "Hello", {
    page_name: default => "pageName",
    library_hash: default => "libraryHash",
});

struct StateWire {
    open: bool,
    closed_by: Option<String>,
    queue: Skipping<QueueEntry>,
}

json_decode_value_struct!(StateWire, "State", {
    open: default => "open",
    closed_by: default => "closedBy",
    queue: default => "queue",
});

impl ValueDecode for State {
    fn decode_value(value: OrderedValue<'_>) -> Result<Self, ValueDecodeError> {
        let wire = StateWire::decode_value(value)?;
        Ok(Self {
            open: wire.open,
            closed_by: wire.closed_by,
            queue: wire.queue.0,
        })
    }
}

json_decode_value_struct!(LibraryUpload, "LibraryUpload", {
    upload_id: required => "uploadId",
    url: required => "url",
    max_bytes: default => "maxBytes",
});

json_decode_value_struct!(LibraryUpdated, "LibraryUpdated", {
    version: default => "version",
    song_count: default => "songCount",
    pack_count: default => "packCount",
    skipped: default => "skipped",
});

json_decode_value_struct!(Started, "Started", {
    song_id: default => "songId",
    removed: default => "removed",
    repeat: default => "repeat",
});

json_decode_value_struct!(Removed, "Removed", {
    title: default => "title",
    name: default => "name",
});

json_decode_value_struct!(ServerError, "ServerError", {
    code: default => "code",
    message: default => "message",
    reason: default => "reason",
    for_type: default => "for",
    upload_id: default => "uploadId",
});

impl Incoming {
    /// `None` for text that isn't a message object with a `type`, or a known
    /// message whose fields have the wrong types.
    pub(super) fn parse(text: &str) -> Option<Self> {
        let message: OrderedValue<'_> = json::decode_str(text).ok()?;
        let OrderedValue::Object(fields) = &message else {
            return None;
        };
        let kind = match fields.iter().find(|(key, _)| key == "type")? {
            (_, OrderedValue::String(kind)) => kind.to_string(),
            _ => return None,
        };
        let parsed = match kind.as_str() {
            "hello" => Self::Hello(Hello::decode_value(message).ok()?),
            "state" => Self::State(State::decode_value(message).ok()?),
            "pong" => Self::Pong,
            "library-upload" => Self::LibraryUpload(LibraryUpload::decode_value(message).ok()?),
            "library-updated" => Self::LibraryUpdated(LibraryUpdated::decode_value(message).ok()?),
            "started" => Self::Started(Started::decode_value(message).ok()?),
            "error" => Self::Error(ServerError::decode_value(message).ok()?),
            _ => Self::Unknown,
        };
        Some(parsed)
    }
}

struct QueueEntryWire {
    id: String,
    song_id: String,
    title: String,
    name: String,
    chart: Lenient<RequestedChart>,
}

json_decode_value_struct!(QueueEntryWire, "QueueEntry", {
    id: required => "id",
    song_id: required => "songId",
    title: default => "title",
    name: default => "name",
    chart: default => "chart",
});

impl ValueDecode for QueueEntry {
    fn decode_value(value: OrderedValue<'_>) -> Result<Self, ValueDecodeError> {
        let wire = QueueEntryWire::decode_value(value)?;
        Ok(Self {
            id: wire.id,
            song_id: wire.song_id,
            title: wire.title,
            name: wire.name,
            chart: wire.chart.0,
        })
    }
}

json_decode_value_struct!(RequestedChart, "RequestedChart", {
    hash: required => "hash",
});

/// `None` for a value that is missing or doesn't decode as `T`, so a chart
/// that doesn't parse leaves the choice to the player instead of losing the
/// request.
struct Lenient<T>(Option<T>);

impl<T> Default for Lenient<T> {
    fn default() -> Self {
        Self(None)
    }
}

impl<T: ValueDecode> ValueDecode for Lenient<T> {
    fn decode_value(value: OrderedValue<'_>) -> Result<Self, ValueDecodeError> {
        Ok(Self(T::decode_value(value).ok()))
    }
}

/// The elements that decode as `T`. A malformed element is skipped and
/// anything but an array is empty, so one bad request can't hide the rest.
struct Skipping<T>(Vec<T>);

impl<T> Default for Skipping<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<T: ValueDecode> ValueDecode for Skipping<T> {
    fn decode_value(value: OrderedValue<'_>) -> Result<Self, ValueDecodeError> {
        let OrderedValue::Array(values) = value else {
            return Ok(Self::default());
        };
        Ok(Self(
            values
                .into_iter()
                .filter_map(|value| T::decode_value(value).ok())
                .collect(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticket_decodes_and_ignores_extra_fields() {
        assert_eq!(
            decode_ticket(
                r#"{"ticket":"9f2c","expiresIn":60,"webSocketUrl":"wss://requestline.arrowcloud.dance/ws","pageName":"Wafles"}"#
            )
            .unwrap(),
            Ticket {
                ticket: "9f2c".into(),
                web_socket_url: "wss://requestline.arrowcloud.dance/ws".into(),
                page_name: Some("Wafles".into()),
            }
        );
        assert!(decode_ticket(r#"{"ticket":"9f2c"}"#).is_err());
        assert!(decode_ticket("nope").is_err());
    }

    #[test]
    fn state_queue_keeps_order_and_skips_what_it_cannot_read() {
        let Some(Incoming::State(State { queue, .. })) = Incoming::parse(
            r#"{"type":"state","open":true,"queue":[
                {"id":"r1","songId":"p/a","title":"A","pack":"p","seconds":90,"name":"one","requestedAt":"t"},
                {"songId":"p/no-id","title":"No id","name":"two"},
                {"id":"r3","songId":"p/c","title":"C","name":"three","chart":{"hash":"cd","meter":"high"}},
                {"id":"r4","songId":"p/d","title":"D","name":"four","chart":{"difficulty":"hard"}},
                {"id":"r5","songId":"p/e","name":"five","chart":{"hash":"ef","difficulty":"easy","meter":3}},
                {"id":"r6","songId":"p/f","title":null,"name":"six"},
                {"id":"r7","songId":"p/g","name":"seven","chart":"ab"}
            ]}"#,
        ) else {
            panic!("not a state message");
        };
        let ids: Vec<&str> = queue.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(
            ids,
            ["r1", "r3", "r4", "r5", "r7"],
            "entries without an id or with a mistyped field are skipped"
        );
        assert_eq!(queue[0].chart, None, "no chart: the player's choice");
        assert_eq!(
            queue[1].chart,
            Some(RequestedChart { hash: "cd".into() }),
            "unread chart fields don't lose the chart"
        );
        assert_eq!(queue[2].chart, None, "a chart without a hash is no chart");
        assert_eq!(queue[3].title, "", "a missing title is empty, not fatal");
        assert_eq!(
            queue[4].chart, None,
            "a chart that isn't an object is no chart"
        );

        for queue in ["null", r#"{"id":"r1"}"#, "7"] {
            let text = format!(r#"{{"type":"state","open":true,"queue":{queue}}}"#);
            let Some(Incoming::State(state)) = Incoming::parse(&text) else {
                panic!("not a state message: {text}");
            };
            assert!(state.queue.is_empty(), "{text}");
        }
    }

    #[test]
    fn outgoing_messages_match_the_contract() {
        let cases = [
            (
                Outgoing::Hello { protocol: 1 },
                r#"{"type":"hello","protocol":1}"#,
            ),
            (Outgoing::Ping, r#"{"type":"ping"}"#),
            (
                Outgoing::SetOpen { open: true },
                r#"{"type":"set-open","open":true}"#,
            ),
            (
                Outgoing::Remove { id: "r\"1".into() },
                r#"{"type":"remove","id":"r\"1"}"#,
            ),
            (Outgoing::LibraryUpload, r#"{"type":"library-upload"}"#),
            (
                Outgoing::LibraryUploaded {
                    upload_id: "u1".into(),
                    hash: "sha256:ab".into(),
                },
                r#"{"type":"library-uploaded","uploadId":"u1","hash":"sha256:ab"}"#,
            ),
            (
                Outgoing::Started {
                    song_id: "altruism2/Bounce Back".into(),
                    chart_hash: "5d8c5de5bce738f4".into(),
                },
                r#"{"type":"started","songId":"altruism2/Bounce Back","chartHash":"5d8c5de5bce738f4"}"#,
            ),
            (
                Outgoing::Ended {
                    song_id: "altruism2/Bounce Back".into(),
                    quit: false,
                },
                r#"{"type":"ended","songId":"altruism2/Bounce Back"}"#,
            ),
            (
                Outgoing::Ended {
                    song_id: "altruism2/Bounce Back".into(),
                    quit: true,
                },
                r#"{"type":"ended","songId":"altruism2/Bounce Back","quit":true}"#,
            ),
        ];
        for (message, json) in cases {
            assert_eq!(message.to_text(), json);
        }
    }

    #[test]
    fn server_messages_parse() {
        assert_eq!(
            Incoming::parse(
                r#"{"type":"hello","protocol":1,"role":"game","userId":"27cf","pageName":"Wafles","isOwner":true,"libraryHash":null}"#
            ),
            Some(Incoming::Hello(Hello {
                page_name: Some("Wafles".into()),
                library_hash: None,
            }))
        );
        assert_eq!(
            Incoming::parse(
                r#"{"type":"state","open":true,"closedBy":null,"gameConnected":true,"queue":[{"id":"r1","songId":"altruism2/Bounce Back","title":"Bounce Back","pack":"altruism2","seconds":131,"name":"AutoPlayCPU","requestedAt":"x","chart":{"hash":"ab","difficulty":"challenge","meter":12}}],"nowPlaying":null,"rules":{"perPerson":2,"cooldownSeconds":60,"maxQueue":20,"meterMin":null,"meterMax":null,"packs":null}}"#
            ),
            Some(Incoming::State(State {
                open: true,
                closed_by: None,
                queue: vec![QueueEntry {
                    id: "r1".into(),
                    song_id: "altruism2/Bounce Back".into(),
                    title: "Bounce Back".into(),
                    name: "AutoPlayCPU".into(),
                    chart: Some(RequestedChart { hash: "ab".into() }),
                }],
            }))
        );
        assert_eq!(
            Incoming::parse(
                r#"{"type":"state","open":false,"closedBy":"idle","gameConnected":true,"queue":[],"nowPlaying":{"songId":"a/b"},"rules":{}}"#
            ),
            Some(Incoming::State(State {
                open: false,
                closed_by: Some("idle".into()),
                queue: Vec::new(),
            }))
        );
        assert_eq!(Incoming::parse(r#"{"type":"pong"}"#), Some(Incoming::Pong));
        assert_eq!(
            Incoming::parse(
                r#"{"type":"library-upload","uploadId":"50fc","url":"https://s3/x?X-Amz=1","expiresIn":300,"maxBytes":10485760}"#
            ),
            Some(Incoming::LibraryUpload(LibraryUpload {
                upload_id: "50fc".into(),
                url: "https://s3/x?X-Amz=1".into(),
                max_bytes: Some(10_485_760),
            }))
        );
        assert_eq!(
            Incoming::parse(
                r#"{"type":"library-updated","version":"50fc","songCount":144,"packCount":5,"chartCount":721,"updatedAt":"t","skipped":0}"#
            ),
            Some(Incoming::LibraryUpdated(LibraryUpdated {
                version: Some("50fc".into()),
                song_count: 144,
                pack_count: 5,
                skipped: 0,
            }))
        );
        assert_eq!(
            Incoming::parse(
                r#"{"type":"started","songId":"altruism2/Bounce Back","removed":{"id":"r1","songId":"altruism2/Bounce Back","title":"Bounce Back","pack":"altruism2","name":"AutoPlayCPU","requestedAt":"t"},"repeat":false}"#
            ),
            Some(Incoming::Started(Started {
                song_id: Some("altruism2/Bounce Back".into()),
                removed: Some(Removed {
                    title: Some("Bounce Back".into()),
                    name: Some("AutoPlayCPU".into()),
                }),
                repeat: false,
            }))
        );
        assert_eq!(
            Incoming::parse(r#"{"type":"started","songId":"a/b","removed":null,"repeat":true}"#),
            Some(Incoming::Started(Started {
                song_id: Some("a/b".into()),
                removed: None,
                repeat: true,
            }))
        );
        assert_eq!(
            Incoming::parse(
                r#"{"type":"error","code":"library-rejected","message":"bad gzip","uploadId":"u1"}"#
            ),
            Some(Incoming::Error(ServerError {
                code: "library-rejected".into(),
                message: Some("bad gzip".into()),
                reason: None,
                for_type: None,
                upload_id: Some("u1".into()),
            }))
        );
        assert!(matches!(
            Incoming::parse(
                r#"{"type":"error","code":"unsupported-protocol","message":"m","supported":[1]}"#
            ),
            Some(Incoming::Error(ServerError { code, .. })) if code == "unsupported-protocol"
        ));
        assert!(matches!(
            Incoming::parse(r#"{"type":"error","code":"refused","reason":"invalid","for":"started"}"#),
            Some(Incoming::Error(ServerError { reason: Some(r), .. })) if r == "invalid"
        ));
        assert!(matches!(
            Incoming::parse(r#"{"type":"error","code":"refused","reason":"invalid","for":"ended"}"#),
            Some(Incoming::Error(ServerError { for_type: Some(f), .. })) if f == "ended"
        ));
    }

    #[test]
    fn unknown_and_malformed_messages() {
        assert_eq!(
            Incoming::parse(r#"{"type":"owner-state","x":1}"#),
            Some(Incoming::Unknown)
        );
        assert_eq!(
            Incoming::parse(r#"{"queue":[],"type":"my-requests"}"#),
            Some(Incoming::Unknown)
        );
        for text in [
            "not json",
            "[1]",
            r#"{"open":true}"#,
            r#"{"type":7}"#,
            r#"{"type":"hello","pageName":5}"#,
            r#"{"type":"library-upload","url":"u"}"#,
        ] {
            assert_eq!(Incoming::parse(text), None, "{text}");
        }
    }
}
