//! Reuse the verified shape of a short global function returning one string.
//! The literal payload alone may differ; names, grammar, lines and all other
//! source bytes are identical. Retain the new chunk's own source name.
use super::*;
use crate::bytecode::{Constant, Op};
use crate::lexer::{DirectScanner, DirectToken, Kind, Lexeme};
use std::ops::Range;

const MAX_SOURCE: usize = 128;

struct Entry {
    source: Box<[u8]>,
    text: Range<usize>,
    quote: u8,
    depth: usize,
    locale: u64,
    program: ProgramOwner,
    child: usize,
}

#[derive(Default)]
pub(super) struct Template(Option<Box<Entry>>);

fn plain_text(bytes: &[u8], quote: u8) -> bool {
    !bytes
        .iter()
        .any(|&b| matches!(b, b'\\' | b'\r' | b'\n' | 0) || b == quote)
}

/// Accept only a complete ordinary function declaration with fixed parameter
/// names and one unescaped, single-line quoted string as its return value.
/// The full parser must already have accepted the first source.
fn span(source: &[u8]) -> Option<(Range<usize>, u8)> {
    if source.len() > MAX_SOURCE || !source.trim_ascii_start().starts_with(b"function") {
        return None;
    }
    let mut scanner = DirectScanner::default();
    let mut token = DirectToken::default();
    macro_rules! next {
        () => {{
            scanner.next(source, &mut token).ok()?;
            token.kind
        }};
    }
    if next!() != Kind::Function || next!() != Kind::Name || next!() != Kind::LParen {
        return None;
    }
    if next!() != Kind::RParen {
        loop {
            if token.kind != Kind::Name {
                return None;
            }
            match next!() {
                Kind::RParen => break,
                Kind::Comma => {
                    next!();
                }
                _ => return None,
            }
        }
    }
    if next!() != Kind::Return || next!() != Kind::String {
        return None;
    }
    let Lexeme::Source { start, end, .. } = scanner.take_text(token) else {
        return None;
    };
    let text = start as usize..end as usize;
    let quote = *source.get(text.start.checked_sub(1)?)?;
    if !matches!(quote, b'\'' | b'"')
        || source.get(text.end) != Some(&quote)
        || !plain_text(source.get(text.clone())?, quote)
        || next!() != Kind::End
        || next!() != Kind::Eof
    {
        return None;
    }
    Some((text, quote))
}

impl Template {
    pub(super) fn find(
        &self,
        source: &[u8],
        name: ChunkName<'_>,
        depth: usize,
        locale: u64,
    ) -> Option<Result<Program, Error>> {
        let entry = self.0.as_ref()?;
        if source.len() > MAX_SOURCE || entry.depth != depth || entry.locale != locale {
            return None;
        }
        let start = entry.text.start;
        let tail = &entry.source[entry.text.end..];
        let end = source.len().checked_sub(tail.len())?;
        if end < start
            || source.get(..start)? != &entry.source[..start]
            || &source[end..] != tail
            || !plain_text(&source[start..end], entry.quote)
        {
            return None;
        }
        let bytes = &source[start..end];
        Some(Program::with_named_constant_pools(
            &entry.program,
            true,
            name,
            |id, _| {
                if id != entry.child {
                    return Ok(None);
                }
                let constant = Constant::try_string(bytes)?;
                Ok(Some(fallible::vec([constant])?.try_into_boxed_slice()?))
            },
        ))
    }

    pub(super) fn remember(&mut self, source: &[u8], depth: usize, locale: u64, program: &Program) {
        let Some((text, quote)) = span(source) else {
            return;
        };
        if locale != crate::locale::revision() || program.data.prototypes.len() != 2 {
            return;
        }
        let root = &program.data.prototypes[program.data.entry as usize];
        let [closure, store, ret] = root.code() else {
            return;
        };
        if closure.op != Op::Closure
            || closure.b != 0
            || store.op != Op::SetGlobal
            || store.a != closure.a
            || ret.op != Op::Return
            || ret.c != 0
            || root.debug.native.is_some()
        {
            return;
        }
        let child = closure.c as usize;
        let Some(proto) = program.data.prototypes.get(child) else {
            return;
        };
        let [load, ret, end] = proto.code() else {
            return;
        };
        if child == program.data.entry as usize
            || proto.debug.native.is_some()
            || proto.vararg
            || proto.compat_arg
            || !proto.upvalues.is_empty()
            || proto.shared_owner().is_some()
            || load.op != Op::Load
            || load.b != 0
            || load.c != 0
            || ret.op != Op::Return
            || ret.a != load.a
            || ret.c != 1
            || end.op != Op::Return
            || end.c != 0
            || proto.constants().len() != 1
            || proto.constants()[0].string(proto.constant_strings()) != Some(&source[text.clone()])
        {
            return;
        }
        let Ok(source) = source.try_boxed() else {
            return;
        };
        if let Ok(entry) = fallible::boxed(Entry {
            source,
            text,
            quote,
            depth,
            locale,
            program: program.data.clone(),
            child,
        }) {
            self.0 = Some(entry);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literal_function_template_preserves_names_and_exact_native_dump() {
        let source = b"function example(a,b) return 'first' end";
        let locale = crate::locale::revision();
        let first = crate::compile_named(source, source).unwrap();
        let mut cache = Template::default();
        cache.remember(source, 0, locale, &first);
        assert!(cache.0.is_some());
        for source in [
            b"function example(a,b) return 'second string' end".as_slice(),
            b"function example(a,b) return '' end".as_slice(),
            b"function example(a,b) return '123456' end".as_slice(),
        ] {
            let alternate = cache
                .find(source, ChunkName::Bytes(source), 0, locale)
                .unwrap()
                .unwrap();
            let expected = crate::compile_named(source, source).unwrap();
            assert_eq!(alternate.data.name(), source);
            assert_eq!(
                crate::chunk51::dump(&alternate.data, alternate.data.entry as usize).unwrap(),
                crate::chunk51::dump(&expected.data, expected.data.entry as usize).unwrap()
            );
            let mut vm = Vm::new();
            vm.execute(&alternate).unwrap();
            let function = vm.global(b"example");
            let actual = vm.call(function, &[]).unwrap()[0];
            let Value::String(actual) = actual else {
                panic!("literal function result")
            };
            let text = span(source).unwrap().0;
            assert_eq!(vm.string_bytes(actual), Some(&source[text]));
        }
        assert!(
            cache
                .find(
                    b"function example(a,b) return 'changed\\n' end",
                    ChunkName::Bytes(source),
                    0,
                    locale
                )
                .is_none()
        );
        assert!(
            cache
                .find(
                    b"function other(a,b) return 'second' end",
                    ChunkName::Bytes(source),
                    0,
                    locale
                )
                .is_none()
        );
        assert!(
            cache
                .find(source, ChunkName::Bytes(source), 1, locale)
                .is_none()
        );
    }
}
