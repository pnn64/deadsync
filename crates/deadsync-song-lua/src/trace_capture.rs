//! Structured trace delivery for diagnostic replay tools.
use deadlib_serialize::json::OrderedValue;
use std::cell::Cell;

type TraceEvent = OrderedValue<'static>;

thread_local! {
    static SINK: Cell<Option<fn(TraceEvent)>> = const { Cell::new(None) };
}

/// Select a trace consumer on this replay thread; `None` restores text logging.
pub fn set_sink(sink: Option<fn(TraceEvent)>) {
    SINK.set(sink);
}

/// Return unconsumed events to the caller for ordinary text logging.
pub(crate) fn emit(event: TraceEvent) -> Option<TraceEvent> {
    if let Some(sink) = SINK.get() {
        sink(event);
        None
    } else {
        Some(event)
    }
}
