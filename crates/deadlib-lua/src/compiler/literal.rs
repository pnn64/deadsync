//! Emit the fixed prototype of a closed chunk returning one literal.
use super::*;
use crate::lexer::{DirectScanner, DirectToken};

pub(crate) enum Literal {
    Scalar(Constant),
    String(Lexeme),
    Variadic { table_line: Option<u32> },
}

pub(crate) fn scan(source: &[u8]) -> Result<Option<(Literal, u32, u32)>, Error> {
    scan_mode::<false>(source)
}

fn scan_mode<const VARIADIC: bool>(source: &[u8]) -> Result<Option<(Literal, u32, u32)>, Error> {
    if source.len() < 128
        && let Some(tail) = source.strip_prefix(b"return [=")
        && let Some(literal) = scan_short_long_string(source.len(), tail)
    {
        return Ok(Some(literal));
    }
    let mut scanner = DirectScanner::default();
    let mut token = DirectToken::default();
    scanner.next(source, &mut token)?;
    if token.kind != Kind::Return {
        return Ok(None);
    }
    let return_line = token.end_line;
    scanner.next(source, &mut token)?;
    let mut value_line = token.end_line;
    let literal = match token.kind {
        Kind::Nil => Literal::Scalar(Constant::Nil),
        Kind::False => Literal::Scalar(Constant::Boolean(false)),
        Kind::True => Literal::Scalar(Constant::Boolean(true)),
        Kind::Number => Literal::Scalar(Constant::Number(token.number())),
        Kind::String => Literal::String(scanner.take_text(token)),
        Kind::Dots if VARIADIC => Literal::Variadic { table_line: None },
        Kind::LBrace if VARIADIC => {
            scanner.next(source, &mut token)?;
            if token.kind != Kind::Dots {
                return Ok(None);
            }
            scanner.next(source, &mut token)?;
            if matches!(token.kind, Kind::Comma | Kind::Semi) {
                scanner.next(source, &mut token)?;
            }
            if token.kind != Kind::RBrace {
                return Ok(None);
            }
            value_line = token.end_line;
            Literal::Variadic {
                table_line: Some(return_line),
            }
        }
        _ => return Ok(None),
    };
    scanner.next(source, &mut token)?;
    let final_line = if token.kind == Kind::Semi {
        let line = token.end_line;
        scanner.next(source, &mut token)?;
        line
    } else {
        value_line
    };
    Ok((token.kind == Kind::Eof).then_some((literal, value_line, final_line)))
}

#[inline(never)]
fn scan_short_long_string(source_len: usize, tail: &[u8]) -> Option<(Literal, u32, u32)> {
    let extra_equals = tail.iter().position(|&byte| byte != b'=')?;
    let body = tail[extra_equals..].strip_prefix(b"[")?;
    let body_start = source_len - body.len();
    let body = body.trim_ascii_end();
    let text_len = body.len().checked_sub(extra_equals + 3)?;
    let (text, closer) = body.split_at(text_len);
    if !closer.starts_with(b"]=")
        || closer.last() != Some(&b']')
        || closer[2..closer.len() - 1] != tail[..extra_equals]
    {
        return None;
    }

    let mut line = 1;
    for (offset, &byte) in text.iter().enumerate() {
        // Check the whole remaining slice so a closer overlapping the suffix
        // also falls back to the ordinary lexer.
        if byte == b'\r' || byte == b']' && body[offset..].starts_with(closer) {
            return None;
        }
        line += u32::from(byte == b'\n');
    }
    let literal = Literal::String(Lexeme::Source {
        start: (body_start + usize::from(text.first() == Some(&b'\n'))) as u32,
        end: (body_start + text_len) as u32,
        string_id: 0,
    });
    Some((literal, line, line))
}

#[inline(never)]
pub(crate) fn compile_literal_return(
    source: &[u8],
    name: ChunkName<'_>,
    spare: &mut Spare,
) -> Result<Option<Program>, Error> {
    let (literal, value_line, final_line) = match scan_mode::<true>(source) {
        Ok(Some(literal)) => literal,
        Err(error) if error.kind() == ErrorKind::Memory => return Err(error),
        _ => return Ok(None),
    };
    if let Literal::Variadic { table_line } = &literal {
        return compile_variadic_return(name, spare, *table_line, value_line, final_line).map(Some);
    }
    let (mut prototypes, mut reused, name_storage) = match spare.code.take(3) {
        Some(saved) => saved.into_parts(),
        None => (
            fallible::with_capacity(1)?,
            PrototypeBody::default(),
            Box::default(),
        ),
    };
    let text;
    let (constant, strings) = match literal {
        Literal::Scalar(value) => (value, &[][..]),
        Literal::String(spelling) => {
            text = spelling;
            let bytes = text.bytes(source);
            let constant = Constant::PooledString {
                start: 0,
                end: bytes.len() as u32,
            };
            (constant, bytes)
        }
        Literal::Variadic { .. } => unreachable!("variadic literal published separately"),
    };
    let nil = matches!(constant, Constant::Nil);
    reused.constant_pool.try_replace_one(constant, strings)?;
    let instructions = [
        Instruction {
            op: Op::Load,
            a: 0,
            b: u16::from(nil),
            c: 0,
        },
        Instruction {
            op: Op::Return,
            a: 0,
            b: 0,
            c: 1,
        },
        Instruction {
            op: Op::Return,
            a: 0,
            b: 0,
            c: 0,
        },
    ];
    // The literal occupies register zero through the first return.
    let metadata = [
        InstructionMetadata {
            line: value_line,
            hook_line: if nil { 0 } else { value_line },
            gc_live: 1 << 16,
        },
        InstructionMetadata {
            line: value_line,
            hook_line: value_line,
            gc_live: (1 << 16) | 1,
        },
        InstructionMetadata {
            line: final_line,
            hook_line: final_line,
            gc_live: 0,
        },
    ];
    let lines = [value_line, final_line];
    let active = &lines[..1 + usize::from(value_line != final_line)];
    let mut debug = reused.debug;
    debug.stack = 2;
    debug.storage.try_replace(
        &mut Vec::new(),
        &mut Vec::new(),
        &mut Vec::new(),
        active,
        &DebugNames::default(),
        &[],
    )?;
    reused
        .instructions
        .try_copy_from(&instructions, &metadata)?;
    prototypes.push(Prototype::new(
        PrototypeBody {
            instructions: reused.instructions,
            gc_maps: RegisterMaps::Prefix { start: 0, len: 2 },
            constant_pool: reused.constant_pool,
            registers: 2,
            vararg: true,
            debug,
            ..PrototypeBody::default()
        },
        [0; 2],
    ));
    let program = Program::try_new_reusing_name(prototypes, 0, name, name_storage)?;
    debug_assert!(program.verify().is_ok());
    Ok(Some(program))
}

// A single open vararg result, optionally collected by a list constructor,
// needs no constants, names, nested compiler state or expression arena.
#[inline(never)]
fn compile_variadic_return(
    name: ChunkName<'_>,
    spare: &mut Spare,
    table_line: Option<u32>,
    value_line: u32,
    final_line: u32,
) -> Result<Program, Error> {
    use crate::bytecode::{OPEN, OPEN_ARGS};
    let count = if table_line.is_some() { 5 } else { 3 };
    let (mut prototypes, mut reused, name_storage) = match spare.code.take(count) {
        Some(saved) => saved.into_parts(),
        None => (
            fallible::with_capacity(1)?,
            PrototypeBody::default(),
            Box::default(),
        ),
    };
    reused.constant_pool.try_replace(&mut Vec::new(), &[])?;
    let instruction = |op, a, b, c| Instruction { op, a, b, c };
    let meta = |line, gc_live| InstructionMetadata {
        line,
        hook_line: line,
        gc_live,
    };
    if let Some(line) = table_line {
        reused.instructions.try_copy_from(
            &[
                instruction(Op::NewTable, 0, 0, 0),
                instruction(Op::Vararg, 1, 0, OPEN),
                instruction(Op::SetList, 0, OPEN_ARGS, 1),
                instruction(Op::Return, 0, 0, 1),
                instruction(Op::Return, 0, 0, 0),
            ],
            &[
                meta(line, 0x10000),
                meta(value_line, 0x20001),
                meta(value_line, 0x20002),
                meta(value_line, 0x10001),
                meta(final_line, 0),
            ],
        )?;
    } else {
        reused.instructions.try_copy_from(
            &[
                instruction(Op::Vararg, 0, 0, OPEN),
                instruction(Op::Return, 0, 0, OPEN),
                instruction(Op::Return, 0, 0, 0),
            ],
            &[
                meta(value_line, 0x10000),
                meta(value_line, 0x10001),
                meta(final_line, 0),
            ],
        )?;
    }
    let mut lines = [0; 3];
    let mut n = 0;
    for line in [table_line.unwrap_or(value_line), value_line, final_line] {
        if n == 0 || lines[n - 1] != line {
            lines[n] = line;
            n += 1;
        }
    }
    let mut debug = reused.debug;
    debug.stack = 2;
    debug.storage.try_replace(
        &mut Vec::new(),
        &mut Vec::new(),
        &mut Vec::new(),
        &lines[..n],
        &DebugNames::default(),
        &[],
    )?;
    prototypes.push(Prototype::new(
        PrototypeBody {
            instructions: reused.instructions,
            constant_pool: reused.constant_pool,
            gc_maps: RegisterMaps::Prefix {
                start: 0,
                len: if table_line.is_some() { 3 } else { 2 },
            },
            registers: 2,
            vararg: true,
            debug,
            ..PrototypeBody::default()
        },
        [0; 2],
    ));
    let program = Program::try_new_reusing_name(prototypes, 0, name, name_storage)?;
    debug_assert!(program.verify().is_ok());
    Ok(program)
}

#[cfg(test)]
#[test]
fn minimal_variadic_returns_match_general_code_metadata_and_native_dump() {
    let mut spare = Spare::default();
    for source in [
        b"return ...".as_slice(),
        b"return {...}",
        b"return \n {\n ...\n } ;",
        b"return \n ...\n;",
        b"return { ... , }",
        b"return { ... ; }",
        b"return {\n ... --comment\n}",
        b"-- leading\r\nreturn -- comment\n{...}\n;",
        b"return ... -- trailing\n",
        b"return { --[[ x ]] ... ; --[[ y ]] }",
    ] {
        let general = crate::compile_named(source, b"=variadic").unwrap();
        let direct = compile_literal_return(source, ChunkName::Bytes(b"=variadic"), &mut spare)
            .unwrap()
            .expect("direct variadic return");
        let got = &direct.data.prototypes[0];
        let expected = &general.data.prototypes[0];
        assert_eq!(got.code().len(), expected.code().len(), "{source:?}");
        for (i, j) in got.code().iter().zip(expected.code()) {
            assert_eq!((i.op, i.a, i.b, i.c), (j.op, j.a, j.b, j.c), "{source:?}");
        }
        assert!(
            got.metadata()
                .iter()
                .zip(expected.metadata().iter())
                .all(|(a, b)| (a.line, a.hook_line, a.gc_live) == (b.line, b.hook_line, b.gc_live)),
            "{source:?}"
        );
        assert!(got.gc_maps.iter().eq(expected.gc_maps.iter()));
        assert_eq!(got.debug.active_lines(), expected.debug.active_lines());
        assert!(got.constants().is_empty());
        assert_eq!(
            crate::chunk51::dump(&direct.data, 0).unwrap(),
            crate::chunk51::dump(&general.data, 0).unwrap(),
            "{source:?}"
        );
    }
    for bad in [
        b"return {...,1}".as_slice(),
        b"return ..., 1",
        b"return {...,;}",
        b"return {...} extra",
        b"return (...)",
    ] {
        assert!(
            compile_literal_return(bad, ChunkName::Bytes(b"=variadic"), &mut spare)
                .unwrap()
                .is_none()
        );
    }
    let mut vm = crate::Vm::new();
    let p=crate::compile(b"local f=assert(loadstring('return {...}'));local a=f(1,nil,3);assert(a[1]==1 and a[2]==nil and a[3]==3);local g=assert(loadstring('return ...'));local x,y,z=g(1,nil,3);assert(x==1 and y==nil and z==3);return true").unwrap();
    assert_eq!(vm.execute(&p).unwrap(), &[crate::Value::Boolean(true)]);
}

#[cfg(test)]
#[test]
fn fixed_literal_prototypes_match_general_compilation() {
    let inputs: &[&[u8]] = &[
        b"return 'hello'",
        b"return[==[\r\nthere\n]==];",
        b"return\n false",
        b"return nil",
        b"return 0",
        b"return .25\r\n; -- a comment",
        b"return \"escaped\\nstring\"\n",
        b"return [==[\nfirst\nlast]==]\n;\n",
        b"return [==[\nfirst\n\0last]==] \r\n",
        b"return [=[\n]=]",
        b"return [=[a\r\nb]=]",
        b"return [=[a]===]=]",
        b"return '';",
    ];
    for &source in inputs {
        let compiled = crate::compile(source).unwrap();
        let direct =
            compile_literal_return(source, ChunkName::Bytes(b"=literal"), &mut Spare::default())
                .unwrap()
                .unwrap();
        let expected = &compiled.data.prototypes[0];
        let actual = &direct.data.prototypes[0];
        assert_eq!(actual.registers, expected.registers, "{source:?}");
        assert_eq!(actual.debug.stack, expected.debug.stack, "{source:?}");
        assert_eq!(
            actual.debug.active_lines(),
            expected.debug.active_lines(),
            "{source:?}"
        );
        assert!(
            actual.gc_maps.iter().eq(expected.gc_maps.iter()),
            "{source:?}"
        );
        for (i, j) in actual.code().iter().zip(expected.code().iter()) {
            assert_eq!((i.op, i.a, i.b, i.c), (j.op, j.a, j.b, j.c), "{source:?}");
        }
        for (i, j) in actual.metadata().iter().zip(expected.metadata().iter()) {
            assert_eq!(
                (i.line, i.hook_line, i.gc_live),
                (j.line, j.hook_line, j.gc_live),
                "{source:?}"
            );
        }
        let mut vm = crate::Vm::new();
        let expected = vm.execute(&compiled).unwrap().to_vec();
        assert_eq!(vm.execute(&direct).unwrap(), expected, "{source:?}");
    }
    for source in [
        b"return 'first', 2".as_slice(),
        b"return nil;;",
        b"return 1; x=2",
        b"return 1 + 2",
        b"returning = nil",
        b"return 'unterminated",
        b"return [=[a]=] .. [=[b]=]",
        b"return [=[a]=]=]",
    ] {
        assert!(
            compile_literal_return(source, ChunkName::Bytes(b"=literal"), &mut Spare::default())
                .unwrap()
                .is_none()
        );
    }
}
