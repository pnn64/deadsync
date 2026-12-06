//! Native argument ownership for state-call audit records (test support only).
use deadlib_collection::SmallVec;
use deadlib_serialize::json::OrderedValue;
use std::fmt;

type Json = OrderedValue<'static>;
type Arguments = SmallVec<[Json; 1]>;

/// The call sites pass borrowed descriptors; inactive audits never allocate
/// the argument vector, clone strings, or decode a broadcast name.
pub(crate) enum StateCallArgs<'a> {
    CurrentSteps {
        player: usize,
        step: Option<(&'a str, &'static str, &'a str)>,
    },
    Screen(&'a str),
    Broadcast(&'a [u8]),
}

impl StateCallArgs<'_> {
    #[inline]
    pub(crate) fn into_values(self) -> Arguments {
        match self {
            Self::CurrentSteps { player, step: None } => {
                SmallVec::from_vec(vec![player.into(), Json::Null])
            }
            Self::CurrentSteps {
                player,
                step: Some((steps_type, difficulty, description)),
            } => SmallVec::from_vec(vec![
                player.into(),
                steps_type.to_owned().into(),
                difficulty.into(),
                description.to_owned().into(),
            ]),
            Self::Screen(name) => SmallVec::from_buf([name.to_owned().into()]),
            Self::Broadcast(name) => {
                SmallVec::from_buf([String::from_utf8_lossy(name).into_owned().into()])
            }
        }
    }
}

#[derive(Clone)]
pub struct SongLuaStateCall {
    pub operation: &'static str,
    pub beat: f32,
    pub second: f32,
    pub args: Arguments,
}

// The retained audit snapshots include Debug records, not just JSON.
// Keep their existing spellings without constructing a second tree.
struct ArgumentDebug<'a>(&'a Json);
impl fmt::Debug for ArgumentDebug<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Json::Null => f.write_str("Null"),
            Json::Bool(value) => write!(f, "Bool({value})"),
            Json::Number(value) => write!(f, "Number({value})"),
            Json::String(value) => write!(f, "String({value:?})"),
            Json::Array(values) => {
                f.write_str("Array ")?;
                f.debug_list()
                    .entries(values.iter().map(ArgumentDebug))
                    .finish()
            }
            Json::Object(fields) => {
                f.write_str("Object ")?;
                f.debug_map()
                    .entries(
                        fields
                            .iter()
                            .map(|(key, value)| (key.as_ref(), ArgumentDebug(value))),
                    )
                    .finish()
            }
        }
    }
}

struct ArgumentsDebug<'a>(&'a [Json]);
impl fmt::Debug for ArgumentsDebug<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list()
            .entries(self.0.iter().map(ArgumentDebug))
            .finish()
    }
}

impl fmt::Debug for SongLuaStateCall {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SongLuaStateCall")
            .field("operation", &self.operation)
            .field("beat", &self.beat)
            .field("second", &self.second)
            .field("args", &ArgumentsDebug(&self.args))
            .finish()
    }
}
