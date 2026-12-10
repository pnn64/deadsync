//! Emit constructor fields in source order and patch the size hints at `}`.
use super::*;
use crate::compiler::expressions::constructor_hint;

impl Frontend<'_, '_, '_> {
    pub(super) fn table(&mut self, dst: u8, depth: u8) -> ParseResult<Value> {
        if depth >= MAX_DEPTH {
            return Err(DirectError::Fallback);
        }
        self.has_table = true;
        let load_line = self.previous_line;
        self.expect(Kind::LBrace)?;
        let saved = self.compiler.function.next;
        let table = if self.compiler.top_temporary(dst) {
            dst
        } else {
            self.alloc()?
        };
        self.compiler.line = load_line;
        let create = self.compiler.emit_direct(Op::NewTable, table, 0, 0)?;
        let list_base = u16::from(table) + 1;
        let mut array = 0;
        let mut records = 0;
        let mut flushed = 0;
        let mut pending = 0;
        while self.token.kind != Kind::RBrace {
            let field_line = self.token.line;
            let scratch = self.compiler.alloc(1)?;
            let (key, value) = match self.token.kind {
                Kind::LBracket => {
                    self.advance()?;
                    let key = self.value_expression(scratch, 0, depth + 1)?;
                    self.compiler.line = self.previous_line;
                    let key = self.operand(key, scratch)?;
                    self.expect(Kind::RBracket)?;
                    self.expect(Kind::Assign)?;
                    let value = if key == u16::from(scratch) {
                        self.debug_stack = self
                            .debug_stack
                            .max(u16::from(scratch) + 1 - self.debug_extra);
                        self.compiler.alloc(1)?
                    } else {
                        scratch
                    };
                    (
                        Some((key, value)),
                        self.value_expression(value, 0, depth + 1)?,
                    )
                }
                Kind::Name => {
                    let name = self.name()?;
                    if self.take(Kind::Assign)? {
                        let key = self.compiler.direct_string_constant(&name)?;
                        (
                            Some(((RK + key) as u16, scratch)),
                            self.value_expression(scratch, 0, depth + 1)?,
                        )
                    } else {
                        let left = self.name_expression(name, scratch, field_line, depth + 1)?;
                        (
                            None,
                            self.expression_tail(left.into(), scratch, 0, depth + 1)?,
                        )
                    }
                }
                _ => (None, self.value_expression(scratch, 0, depth + 1)?),
            };

            let value_end = self.previous_line;
            let mut discharge = self.token.end_line;
            match self.token.kind {
                Kind::Comma | Kind::Semi => {
                    self.advance()?;
                    if self.token.kind == Kind::RBrace {
                        discharge = self.token.end_line;
                    }
                }
                Kind::RBrace => {}
                _ => return Err(DirectError::Fallback),
            }

            if let Some((key, reg)) = key {
                // The general compiler leaves the value's emitted call at
                // its argument-start line before storing the record field.
                // Multiline shorthand/function calls do not use the final
                // closing delimiter line for this SETTABLE.
                self.compiler.line = if value.yes.is_empty()
                    && value.no.is_empty()
                    && let Value::Call(_, pc) = value.value
                {
                    self.compiler
                        .function
                        .line_pairs
                        .line(self.compiler.function.code[pc as usize].metadata)
                } else {
                    value_end
                };
                let operand = self.operand(value, reg)?;
                if operand == u16::from(reg) {
                    self.debug_stack = self.debug_stack.max(u16::from(reg) + 1 - self.debug_extra);
                }
                if key as u32 >= RK && operand as u32 >= RK {
                    self.compiler.alloc(1)?;
                }
                self.compiler
                    .emit_direct(Op::SetTable, table, key, u32::from(operand))?;
                self.compiler.reset(u16::from(scratch));
                records += 1;
                continue;
            }

            self.debug_stack = self
                .debug_stack
                .max(u16::from(scratch) + 1 - self.debug_extra);
            pending += 1;
            // Only the last list field can contribute an open result range.
            if self.token.kind == Kind::RBrace
                && let Value::Call(_, pc) | Value::Vararg(_, pc) = value.value
            {
                let call = &mut self.compiler.function.code[pc as usize];
                call.c = OPEN;
                self.compiler.line = self.compiler.function.line_pairs.line(call.metadata);
                self.compiler
                    .emit_direct(Op::SetList, table, OPEN_ARGS, flushed + 1)?;
                self.compiler.reset(list_base);
                pending = 0;
                break;
            }
            self.compiler.line = discharge;
            self.write(value, scratch)?;
            array += 1;
            if pending == 50 {
                self.compiler
                    .emit_direct(Op::SetList, table, pending, flushed + 1)?;
                self.compiler.reset(list_base);
                flushed += u32::from(pending);
                pending = 0;
            }
        }
        self.expect(Kind::RBrace)?;
        self.compiler.line = self.previous_line;
        if pending != 0 {
            self.compiler
                .emit_direct(Op::SetList, table, pending, flushed + 1)?;
        }
        let create = &mut self.compiler.function.code[create];
        create.b = constructor_hint(array);
        create.c = u32::from(constructor_hint(records));
        if table != dst {
            self.compiler
                .emit_direct(Op::Move, dst, u16::from(table), 0)?;
        }
        self.compiler.reset(saved);
        Ok(Value::Register(dst))
    }
}
