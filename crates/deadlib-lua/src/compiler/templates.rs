//! Reuse identical short leaf functions in the compiler workspace.
use super::*;
use crate::bytecode::SharedLeaf;

// A bounded direct-mapped hot leaf cache. Most closed chunks need only a
// handful of distinct leaves; a collision is always an ordinary compile.
const SLOTS: usize = 16;

#[derive(Clone, Copy, Default)]
pub(super) struct Source {
    fingerprint: u64,
    offsets: [u32; 2],
}

impl Source {
    pub(super) fn new(input: &[u8], offsets: [u32; 2]) -> Option<Self> {
        (offsets[0] != offsets[1]).then(|| Self {
            fingerprint: crate::hash::hash_bytes(&input[offsets[0] as usize..offsets[1] as usize]),
            offsets,
        })
    }

    fn bytes(self, input: &[u8]) -> &[u8] {
        &input[self.offsets[0] as usize..self.offsets[1] as usize]
    }

    fn slot(self) -> usize {
        self.fingerprint as usize % SLOTS
    }
}

struct CachedLeaf {
    source: Box<[u8]>,
    shared: SharedLeaf,
}

#[derive(Default)]
struct Slot {
    // A real Source always has distinct offsets. The empty span denotes
    // no current observation without adding an Option discriminant.
    current: Source,
    origin: u32,
    seen: u64,
    seen_valid: bool,
    // Retained bodies are much less common than one-compile observations.
    // Allocate their larger owner only on the second sighting.
    cached: Option<Box<CachedLeaf>>,
}

#[derive(Default)]
pub(super) struct Templates {
    slots: Vec<Slot>,
    // Every retained observation belongs to the same compilation locale.
    locale: Option<u64>,
}

impl Templates {
    pub(super) fn begin(&mut self, locale: Option<u64>) {
        if locale.is_some() {
            let changed = self.locale != locale;
            for slot in &mut self.slots {
                slot.current.offsets = [0; 2];
                if changed {
                    slot.seen_valid = false;
                    slot.cached = None;
                }
            }
        } else {
            self.slots.clear();
        }
        self.locale = locale;
    }

    pub(super) fn remember(
        &mut self,
        source: Source,
        id: u32,
        prototype: &mut Prototype,
        input: &[u8],
        locale: Option<u64>,
    ) -> Result<(), Error> {
        if prototype.upvalues.is_empty()
            && prototype.bindings.is_empty()
            && prototype.code().iter().all(|i| i.op != Op::Closure)
            && prototype.template_lines_valid()
        {
            if self.slots.is_empty() {
                fallible::reserve(&mut self.slots, SLOTS)?;
                self.slots.resize_with(SLOTS, Slot::default);
            }
            debug_assert_eq!(locale, self.locale);
            let slot = &mut self.slots[source.slot()];
            if locale.is_some() {
                // Allocate retained code after a second sighting. Cache hits
                // still compare every byte of the source fragment.
                if slot.seen_valid && slot.seen == source.fingerprint {
                    let bytes = source.bytes(input).try_boxed()?;
                    slot.cached = Some(fallible::boxed(CachedLeaf {
                        source: bytes,
                        shared: prototype.retain_leaf(id)?,
                    })?);
                } else {
                    slot.seen = source.fingerprint;
                    slot.seen_valid = true;
                    slot.cached = None;
                }
            }
            slot.current = source;
            slot.origin = id;
        }
        Ok(())
    }
}

impl Compiler<'_, '_> {
    pub(super) fn reuse_template(
        &mut self,
        source: Source,
        line: u32,
    ) -> Result<Option<u32>, Error> {
        let Some(slot) = self.templates.slots.get_mut(source.slot()) else {
            return Ok(None);
        };
        let id = self.prototypes.len() as u32;
        let cached = slot.current;
        if cached.offsets[0] != cached.offsets[1]
            && cached.fingerprint == source.fingerprint
            && (cached.offsets == source.offsets
                || cached.bytes(self.source) == source.bytes(self.source))
        {
            let origin = slot.origin;
            let prototype = self.prototypes[origin as usize].reuse_leaf(origin, line)?;
            Self::push_prototype(&mut self.prototypes, prototype)?;
            return Ok(Some(id));
        }
        if self.template_locale.is_some()
            && let Some(cached) = &slot.cached
            && slot.seen_valid
            && slot.seen == source.fingerprint
            && *cached.source == *source.bytes(self.source)
        {
            let prototype = cached.shared.for_owner(id, line);
            Self::push_prototype(&mut self.prototypes, prototype)?;
            slot.current = source;
            slot.origin = id;
            return Ok(Some(id));
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Value, Vm, parser};

    #[test]
    fn reused_bodies_take_the_new_owner_and_lines_and_respect_captures() {
        fn compile(spare: &mut Spare, source: &str, fragmented: bool, locale: u64) -> Program {
            let mut parser = parser::Parser::try_new_in(&mut parser::Spare::default(), 0).unwrap();
            if fragmented {
                for end in (17..source.len()).step_by(17) {
                    assert!(
                        parser
                            .resume(&source.as_bytes()[..end], false)
                            .unwrap()
                            .is_none()
                    );
                }
            }
            let mut ast = parser.resume(source.as_bytes(), true).unwrap().unwrap();
            compile_in(
                &mut ast,
                source.as_bytes(),
                ChunkName::Bytes(b"=leaf"),
                spare,
                locale,
            )
            .unwrap()
        }

        let padding = "a".repeat(2048);
        let leaf = "function(v)\n    return v + value\nend";
        let locale = crate::locale::revision();
        let mut spare = Spare::default();
        let first = compile(
            &mut spare,
            &format!("--{padding}\nreturn {leaf}"),
            false,
            locale,
        );
        assert_eq!(first.data.prototypes[0].shared_owner(), None);
        let warm = compile(
            &mut spare,
            &format!("--{padding}\n\nreturn {leaf}"),
            false,
            locale,
        );
        assert_eq!(warm.data.prototypes[0].shared_owner(), Some(0));

        let moved = format!(
            "--{padding}\nlocal other = 11\nlocal function unused() return other end\nreturn {leaf},\n{leaf}"
        );
        let rebased = compile(&mut spare, &moved, true, locale);
        for (index, line) in [(1, 4), (2, 7)] {
            let prototype = &rebased.data.prototypes[index];
            assert_eq!(prototype.shared_owner(), Some(1));
            assert_eq!(prototype.defined, [line, line + 2]);
            assert_eq!(prototype.debug_line(0), i64::from(line + 1));
        }

        let captured = compile(
            &mut spare,
            &format!("--{padding}\nlocal value = 9\nreturn {leaf}"),
            false,
            locale,
        );
        assert_eq!(captured.data.prototypes[0].upvalues.len(), 1);
        let changed_locale = compile(&mut spare, &moved, true, locale.wrapping_sub(1));
        assert_eq!(changed_locale.data.prototypes[1].shared_owner(), None);
        assert_eq!(changed_locale.data.prototypes[2].shared_owner(), None);
        drop(spare);

        let mut vm = Vm::new();
        vm.set_global(b"value", Value::Number(5.0)).unwrap();
        let [a, b] = *vm.execute(&rebased).unwrap() else {
            panic!("both relocated leaves");
        };
        let second = vm.pin(b).unwrap();
        assert_eq!(
            vm.call(a, &[Value::Number(37.0)]).unwrap(),
            [Value::Number(42.0)]
        );
        assert_eq!(
            vm.call(vm.rooted(second).unwrap(), &[Value::Number(37.0)])
                .unwrap(),
            [Value::Number(42.0)]
        );
        let callback = vm.execute(&captured).unwrap()[0];
        assert_eq!(
            vm.call(callback, &[Value::Number(33.0)]).unwrap(),
            [Value::Number(42.0)]
        );
    }
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(size_of::<Slot>() <= 40);
