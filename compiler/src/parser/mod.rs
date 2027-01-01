use crate::ast::*;
use crate::lexer::{Token, TokenKind};

#[derive(Debug, Clone)]
pub struct ParseError {
    pub message: String,
    pub line: usize,
    pub col: usize,
}

pub struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    paren_depth: usize,
    no_struct_literal: bool,
}

type PResult<T> = Result<T, ParseError>;

/// The types `as` converts numbers to; any other name after `as` is a unit.
fn is_numeric_type(name: &str) -> bool {
    matches!(name, "Int" | "Int64" | "Float" | "Float64" | "Float32")
        || IntKind::from_name(name).is_some()
}

/// The value of type `Void`, which `()` writes: a block with nothing in it.
fn nothing() -> Expr {
    Expr::Block(Block {
        stmts: vec![],
        tail: None,
    })
}

impl Parser {
    pub fn new(tokens: Vec<Token>) -> Self {
        Parser {
            tokens,
            pos: 0,
            paren_depth: 0,
            no_struct_literal: false,
        }
    }

    fn parse_expr_no_struct(&mut self) -> PResult<Expr> {
        let saved = self.no_struct_literal;
        self.no_struct_literal = true;
        let result = self.parse_expr();
        self.no_struct_literal = saved;
        result
    }

    /// Between brackets or braces a record literal cannot be taken for the block of an `if`.
    fn enclosed<T>(&mut self, parse: impl FnOnce(&mut Self) -> PResult<T>) -> PResult<T> {
        let saved = std::mem::replace(&mut self.no_struct_literal, false);
        let result = parse(self);
        self.no_struct_literal = saved;
        result
    }

    /// Recuperación de errores a nivel de declaración: si un ítem de nivel
    /// superior falla al parsear, se registra el error y se sincroniza en la
    /// siguiente palabra clave que inicia una declaración, en vez de detener
    /// todo el archivo en el primer error — así se reportan de una vez todos
    /// los errores de sintaxis del archivo, no solo el primero.
    pub fn parse_program(mut self) -> (Vec<Item>, Vec<ParseError>) {
        let mut items = Vec::new();
        let mut errors = self.register_unit_declarations();
        while !self.check(&TokenKind::Eof) {
            if self.at_unit_declaration() {
                // Already registered by `register_unit_declarations`.
                let line = self.peek().line;
                while !self.check(&TokenKind::Eof) && self.peek().line == line {
                    self.advance();
                }
                continue;
            }
            let checkpoint = self.pos;
            match self.parse_item() {
                Ok(item) => items.push(item),
                Err(mut e) => {
                    if let Some(hint) = self.hint(checkpoint, &e.message) {
                        e.message = format!("{}. {hint}", e.message);
                    }
                    errors.push(e);
                    if self.pos == checkpoint {
                        self.advance();
                    }
                    self.synchronize_to_item_boundary();
                }
            }
        }
        (items, errors)
    }

    fn at_unit_declaration(&self) -> bool {
        matches!(
            self.peek().kind,
            TokenKind::Unit | TokenKind::Dimension | TokenKind::Define
        ) && (self.pos == 0 || self.tokens[self.pos - 1].line != self.peek().line)
    }

    /// `dimension D`, `unit X : D` and `define 1 X = 2.5 Y` (document 01
    /// §3.5) are registered before anything else is parsed, dimensions first,
    /// then units, then definitions, so every expression in the program (and
    /// the parser's own unit-literal rule) already knows them.
    fn register_unit_declarations(&mut self) -> Vec<ParseError> {
        let mut errors = Vec::new();
        for kind in [TokenKind::Dimension, TokenKind::Unit, TokenKind::Define] {
            for start in 0..self.tokens.len() {
                if self.tokens[start].kind != kind
                    || (start > 0 && self.tokens[start - 1].line == self.tokens[start].line)
                {
                    continue;
                }
                self.pos = start;
                if let Err(e) = self.unit_declaration() {
                    errors.push(e);
                }
            }
        }
        self.pos = 0;
        errors
    }

    fn unit_declaration(&mut self) -> PResult<()> {
        let keyword = self.peek().kind.clone();
        let line = self.peek().line;
        self.advance();
        let semantic = |this: &Self, result: Result<(), String>| result.map_err(|m| this.error(&m));
        match keyword {
            TokenKind::Dimension => {
                let name = self.expect_ident()?;
                semantic(self, crate::types::declare_dimension(&name))?;
            }
            TokenKind::Unit => {
                let symbol = self.expect_ident()?;
                self.expect(&TokenKind::Colon)?;
                let dim = self.dimension_expr()?;
                semantic(self, crate::types::declare_unit(&symbol, dim))?;
            }
            _ => {
                let left = self.number_literal()?;
                let symbol = self.expect_ident()?;
                self.expect(&TokenKind::Eq)?;
                let right = self.number_literal()?;
                let mut unit = self.expect_ident()?;
                self.unit_exponent(&mut unit, line)?;
                self.unit_tail(&mut unit, line)?;
                let target = crate::types::resolve_unit_expr(&unit)
                    .map_err(|u| self.error(&format!("unknown unit '{u}' in 'define'")))?;
                let own = crate::types::unit_info(&symbol).map(|(d, _)| d);
                if let Some(own) = own {
                    if own != target {
                        return Err(self.error(&format!(
                            "'define' relates units of different dimensions: {} is {}, {} is {}",
                            symbol,
                            crate::types::dim_describe(&own),
                            unit,
                            crate::types::dim_describe(&target)
                        )));
                    }
                }
                let factor =
                    crate::types::resolve_unit_factor(&unit).map_err(|u| self.error(&u))?;
                semantic(
                    self,
                    crate::types::define_unit(&symbol, right * factor / left),
                )?;
            }
        }
        if !self.check(&TokenKind::Eof) && self.peek().line == line {
            return Err(self.error("unexpected tokens after the declaration"));
        }
        Ok(())
    }

    fn number_literal(&mut self) -> PResult<f64> {
        match self.peek().kind.clone() {
            TokenKind::IntLiteral(n) => {
                self.advance();
                Ok(n as f64)
            }
            TokenKind::FloatLiteral(f) => {
                self.advance();
                Ok(f)
            }
            other => Err(self.error(&format!("expected a number, found {}", self.found()))),
        }
    }

    /// `Mass / (Length * Time^2)`: base, named and declared dimensions.
    fn dimension_expr(&mut self) -> PResult<crate::types::Dimension> {
        let mut dim = self.dimension_term()?;
        loop {
            if self.eat(&TokenKind::Star) {
                dim = crate::types::dim_mul(&dim, &self.dimension_term()?);
            } else if self.eat(&TokenKind::Slash) {
                dim = crate::types::dim_div(&dim, &self.dimension_term()?);
            } else {
                return Ok(dim);
            }
        }
    }

    fn dimension_term(&mut self) -> PResult<crate::types::Dimension> {
        let base = if self.eat(&TokenKind::LParen) {
            let inner = self.dimension_expr()?;
            self.expect(&TokenKind::RParen)?;
            inner
        } else {
            let name = self.expect_ident()?;
            let known = matches!(
                name.as_str(),
                "Length"
                    | "Mass"
                    | "Time"
                    | "Temperature"
                    | "ElectricCurrent"
                    | "AmountOfSubstance"
                    | "LuminousIntensity"
                    | "Currency"
                    | "Information"
                    | "Dimensionless"
            ) || crate::types::named_dimension(&name).is_some()
                || crate::types::is_user_dimension(&name);
            if !known {
                return Err(self.error(&format!(
                    "unknown dimension '{name}' (declare it with 'dimension {name}')"
                )));
            }
            if name == "Dimensionless" {
                crate::types::Dimension::new()
            } else {
                crate::types::dimension_from_name(&name)
            }
        };
        if self.eat(&TokenKind::Caret) {
            let negative = self.eat(&TokenKind::Minus);
            let exp = self.expect_int()? as i32;
            return Ok(crate::types::dim_pow(
                &base,
                if negative { -exp } else { exp },
            ));
        }
        Ok(base)
    }

    fn synchronize_to_item_boundary(&mut self) {
        while !self.check(&TokenKind::Eof) {
            if matches!(
                self.peek().kind,
                TokenKind::Fn
                    | TokenKind::Record
                    | TokenKind::Enum
                    | TokenKind::Impl
                    | TokenKind::Trait
                    | TokenKind::Import
                    | TokenKind::Pub
            ) {
                return;
            }
            self.advance();
        }
    }

    fn parse_item(&mut self) -> PResult<Item> {
        let is_pub = self.eat(&TokenKind::Pub);
        if self.check(&TokenKind::Fn) {
            Ok(Item::Function(self.parse_function(is_pub)?))
        } else if self.check(&TokenKind::Record) {
            Ok(Item::Record(self.parse_record(is_pub)?))
        } else if self.check(&TokenKind::Enum) {
            Ok(Item::Enum(self.parse_enum(is_pub)?))
        } else if self.check(&TokenKind::Impl) {
            Ok(Item::Impl(self.parse_impl()?))
        } else if self.check(&TokenKind::Import) {
            Ok(Item::Import(self.parse_import(is_pub)?))
        } else if self.check(&TokenKind::Trait) {
            Ok(Item::Trait(self.parse_trait(is_pub)?))
        } else {
            Err(self.error("expected a top-level item (e.g. 'fn', 'record', 'enum', 'impl', 'import', 'trait')"))
        }
    }

    fn parse_trait(&mut self, is_pub: bool) -> PResult<TraitDecl> {
        let span = self.current_span();
        self.expect(&TokenKind::Trait)?;
        let name = self.expect_ident()?;
        let generics = if self.check(&TokenKind::Lt) {
            self.parse_generic_params()?
        } else {
            Vec::new()
        };
        let mut supertraits = Vec::new();
        if self.eat(&TokenKind::Colon) {
            supertraits.push(self.expect_type_name()?);
            while self.eat(&TokenKind::Plus) {
                supertraits.push(self.expect_type_name()?);
            }
        }
        self.expect(&TokenKind::LBrace)?;
        let mut methods = Vec::new();
        while !self.check(&TokenKind::RBrace) {
            self.expect(&TokenKind::Fn)?;
            let mname = self.expect_ident()?;
            let mgenerics = if self.check(&TokenKind::Lt) {
                self.parse_generic_params()?
            } else {
                Vec::new()
            };
            self.expect(&TokenKind::LParen)?;
            let params = self.parse_param_list()?;
            self.expect(&TokenKind::RParen)?;
            self.expect(&TokenKind::Arrow)?;
            let return_type = self.parse_type()?;
            let default_body = if self.check(&TokenKind::LBrace) {
                Some(self.parse_block()?)
            } else {
                None
            };
            methods.push(TraitMethodSig {
                name: mname,
                generics: mgenerics,
                params,
                return_type,
                default_body,
            });
        }
        self.expect(&TokenKind::RBrace)?;
        Ok(TraitDecl {
            name,
            module_path: Vec::new(),
            is_pub,
            generics,
            supertraits,
            methods,
            span,
            source_file: None,
        })
    }

    fn parse_import(&mut self, is_pub: bool) -> PResult<ImportDecl> {
        self.expect(&TokenKind::Import)?;
        let mut path = vec![self.expect_ident()?];
        while self.check(&TokenKind::Dot) && !self.check_at(1, &TokenKind::LBrace) {
            self.advance();
            path.push(self.expect_ident()?);
        }
        let mut names = None;
        if self.eat(&TokenKind::Dot) {
            self.expect(&TokenKind::LBrace)?;
            let mut list = Vec::new();
            loop {
                list.push(self.expect_ident()?);
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
            self.expect(&TokenKind::RBrace)?;
            names = Some(list);
        }
        let alias = if names.is_none() && self.eat(&TokenKind::As) {
            Some(self.expect_ident()?)
        } else {
            None
        };
        Ok(ImportDecl {
            is_pub,
            path,
            alias,
            names,
        })
    }

    fn parse_derive_list(&mut self) -> PResult<Vec<String>> {
        let mut derives = Vec::new();
        if self.eat(&TokenKind::Colon) {
            loop {
                derives.push(self.expect_ident()?);
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
        }
        Ok(derives)
    }

    fn parse_record(&mut self, is_pub: bool) -> PResult<RecordDecl> {
        let span = self.current_span();
        self.expect(&TokenKind::Record)?;
        let name = self.expect_ident()?;
        let generics = if self.check(&TokenKind::Lt) {
            self.parse_generic_params()?
        } else {
            Vec::new()
        };
        let derives = self.parse_derive_list()?;
        self.expect(&TokenKind::LBrace)?;
        let mut fields = Vec::new();
        while !self.check(&TokenKind::RBrace) {
            let field_pub = self.eat(&TokenKind::Pub);
            let field_mut = self.eat(&TokenKind::Mut);
            let fname = self.expect_ident()?;
            self.expect(&TokenKind::Colon)?;
            let ty = self.parse_type()?;
            let default = if self.eat(&TokenKind::Eq) {
                Some(self.parse_expr()?)
            } else {
                None
            };
            fields.push(FieldDecl {
                name: fname,
                is_pub: field_pub,
                is_mut: field_mut,
                ty,
                default,
            });
        }
        self.expect(&TokenKind::RBrace)?;
        Ok(RecordDecl {
            name,
            module_path: Vec::new(),
            is_pub,
            generics,
            derives,
            fields,
            span,
            source_file: None,
        })
    }

    fn parse_enum(&mut self, is_pub: bool) -> PResult<EnumDecl> {
        let span = self.current_span();
        self.expect(&TokenKind::Enum)?;
        let name = self.expect_ident()?;
        let generics = if self.check(&TokenKind::Lt) {
            self.parse_generic_params()?
        } else {
            Vec::new()
        };
        let derives = self.parse_derive_list()?;
        self.expect(&TokenKind::LBrace)?;
        let mut variants = Vec::new();
        while !self.check(&TokenKind::RBrace) {
            let vname = self.expect_ident()?;
            let mut fields = Vec::new();
            if self.eat(&TokenKind::LParen) {
                if !self.check(&TokenKind::RParen) {
                    loop {
                        if matches!(self.peek().kind, TokenKind::Ident(_))
                            && self.check_at(1, &TokenKind::Colon)
                        {
                            let fname = self.expect_ident()?;
                            self.advance();
                            fields.push(VariantFieldDecl {
                                name: Some(fname),
                                ty: self.parse_type()?,
                            });
                        } else {
                            fields.push(VariantFieldDecl {
                                name: None,
                                ty: self.parse_type()?,
                            });
                        }
                        if !self.eat(&TokenKind::Comma) {
                            break;
                        }
                    }
                }
                self.expect(&TokenKind::RParen)?;
            }
            variants.push(VariantDecl {
                name: vname,
                fields,
            });
        }
        self.expect(&TokenKind::RBrace)?;
        Ok(EnumDecl {
            name,
            module_path: Vec::new(),
            is_pub,
            generics,
            derives,
            variants,
            span,
            source_file: None,
        })
    }

    fn parse_impl(&mut self) -> PResult<ImplDecl> {
        let span = self.current_span();
        self.expect(&TokenKind::Impl)?;
        let generics = if self.check(&TokenKind::Lt) {
            self.parse_generic_params()?
        } else {
            Vec::new()
        };
        let first = self.expect_type_name()?;
        let first_args = if self.check(&TokenKind::Lt) {
            self.parse_type_args()?
        } else {
            Vec::new()
        };
        let (trait_name, trait_args, type_name, type_args) = if self.eat(&TokenKind::For) {
            let type_name = self.expect_type_name()?;
            let type_args = if self.check(&TokenKind::Lt) {
                self.parse_type_args()?
            } else {
                Vec::new()
            };
            (Some(first), first_args, type_name, type_args)
        } else {
            (None, Vec::new(), first, first_args)
        };
        self.expect(&TokenKind::LBrace)?;
        let mut methods = Vec::new();
        while !self.check(&TokenKind::RBrace) {
            methods.push(self.parse_function(false)?);
        }
        self.expect(&TokenKind::RBrace)?;
        Ok(ImplDecl {
            generics,
            trait_name,
            trait_args,
            type_name,
            type_args,
            module_path: Vec::new(),
            methods,
            span,
            source_file: None,
        })
    }

    fn parse_function(&mut self, is_pub: bool) -> PResult<FunctionDecl> {
        let span = self.current_span();
        self.expect(&TokenKind::Fn)?;
        let name = self.expect_ident()?;
        let generics = if self.check(&TokenKind::Lt) {
            self.parse_generic_params()?
        } else {
            Vec::new()
        };
        self.expect(&TokenKind::LParen)?;
        let params = self.parse_param_list()?;
        self.expect(&TokenKind::RParen)?;
        self.expect(&TokenKind::Arrow)?;
        let return_type = self.parse_type()?;
        let body = self.parse_block()?;
        Ok(FunctionDecl {
            name,
            is_pub,
            generics,
            params,
            return_type,
            body,
            span,
            source_file: None,
        })
    }

    fn parse_generic_params(&mut self) -> PResult<Vec<GenericParam>> {
        self.expect(&TokenKind::Lt)?;
        let mut params = Vec::new();
        loop {
            let name = self.expect_ident()?;
            let mut bounds = Vec::new();
            if self.eat(&TokenKind::Colon) {
                loop {
                    bounds.push(self.expect_bound()?);
                    if !self.eat(&TokenKind::Plus) {
                        break;
                    }
                }
            }
            params.push(GenericParam { name, bounds });
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::Gt)?;
        Ok(params)
    }

    fn expect_bound(&mut self) -> PResult<String> {
        if self.eat(&TokenKind::Dimension) {
            return Ok("Dimension".to_string());
        }
        self.expect_type_name()
    }

    /// A type's name, which may say its module: `geometry.Shape`.
    fn expect_type_name(&mut self) -> PResult<String> {
        let mut name = self.expect_ident()?;
        if self.eat(&TokenKind::Dot) {
            name.push('.');
            name.push_str(&self.expect_ident()?);
        }
        Ok(name)
    }

    fn parse_param_list(&mut self) -> PResult<Vec<Param>> {
        let mut params = Vec::new();
        if self.check(&TokenKind::RParen) {
            return Ok(params);
        }
        if self.check(&TokenKind::SelfLower) {
            self.advance();
            params.push(Param {
                name: "self".to_string(),
                ty: Type::Named("Self".to_string(), vec![]),
                default: None,
                is_mut: false,
            });
            if !self.eat(&TokenKind::Comma) {
                return Ok(params);
            }
        } else if self.check(&TokenKind::Mut) && self.check_at(1, &TokenKind::SelfLower) {
            self.advance();
            self.advance();
            params.push(Param {
                name: "self".to_string(),
                ty: Type::Named("Self".to_string(), vec![]),
                default: None,
                is_mut: true,
            });
            if !self.eat(&TokenKind::Comma) {
                return Ok(params);
            }
        }
        loop {
            let name = self.expect_ident()?;
            self.expect(&TokenKind::Colon)?;
            let ty = self.parse_type()?;
            let default = if self.eat(&TokenKind::Eq) {
                Some(self.parse_expr()?)
            } else {
                None
            };
            params.push(Param {
                name,
                ty,
                default,
                is_mut: false,
            });
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        Ok(params)
    }

    fn parse_type(&mut self) -> PResult<Type> {
        let mut ty = self.parse_type_atom()?;
        loop {
            if self.eat(&TokenKind::Star) {
                ty = Type::Mul(Box::new(ty), Box::new(self.parse_type_atom()?));
            } else if self.eat(&TokenKind::Slash) {
                ty = Type::Div(Box::new(ty), Box::new(self.parse_type_atom()?));
            } else if self.eat(&TokenKind::Caret) {
                let exp = self.expect_int()?;
                ty = Type::Pow(Box::new(ty), exp);
            } else {
                break;
            }
        }
        Ok(ty)
    }

    fn parse_type_atom(&mut self) -> PResult<Type> {
        if self.eat(&TokenKind::Dyn) {
            let mut names = vec![self.expect_type_name()?];
            while self.eat(&TokenKind::Plus) {
                names.push(self.expect_type_name()?);
            }
            return Ok(Type::Dyn(names));
        }
        if self.eat(&TokenKind::Fn) {
            self.expect(&TokenKind::LParen)?;
            let mut params = Vec::new();
            if !self.check(&TokenKind::RParen) {
                loop {
                    params.push(self.parse_type()?);
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                }
            }
            self.expect(&TokenKind::RParen)?;
            self.expect(&TokenKind::Arrow)?;
            let ret = self.parse_type()?;
            return Ok(Type::Fn(params, Box::new(ret)));
        }
        let name = if self.eat(&TokenKind::SelfUpper) {
            "Self".to_string()
        } else {
            self.expect_type_name()?
        };
        let mut args = Vec::new();
        if self.eat(&TokenKind::Lt) {
            loop {
                args.push(self.parse_type()?);
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
            self.expect(&TokenKind::Gt)?;
        }
        Ok(Type::Named(name, args))
    }

    fn parse_block(&mut self) -> PResult<Block> {
        self.enclosed(Self::parse_block_body)
    }

    fn parse_block_body(&mut self) -> PResult<Block> {
        self.expect(&TokenKind::LBrace)?;
        let saved_depth = self.paren_depth;
        self.paren_depth = 0;
        let mut stmts = Vec::new();
        let mut tail = None;
        while !self.check(&TokenKind::RBrace) {
            let stmt = self.parse_statement()?;
            if self.check(&TokenKind::RBrace) {
                if let Stmt::Expr(e) = &stmt.stmt {
                    tail = Some(Box::new(e.clone()));
                    break;
                }
            }
            stmts.push(stmt);
        }
        self.paren_depth = saved_depth;
        self.expect(&TokenKind::RBrace)?;
        Ok(Block { stmts, tail })
    }

    fn parse_statement(&mut self) -> PResult<LocatedStmt> {
        let span = self.current_span();
        if self.eat(&TokenKind::Return) {
            let value = if self.check(&TokenKind::RBrace) || self.check(&TokenKind::Comma) {
                None
            } else {
                Some(self.parse_expr()?)
            };
            return Ok(self.located(Stmt::Return(value), span));
        }
        if self.eat(&TokenKind::Break) {
            let value = if self.check(&TokenKind::RBrace) || self.check(&TokenKind::Comma) {
                None
            } else {
                Some(self.parse_expr()?)
            };
            return Ok(self.located(Stmt::Break(value), span));
        }
        if self.eat(&TokenKind::Continue) {
            return Ok(self.located(Stmt::Continue, span));
        }
        if self.eat(&TokenKind::For) {
            let pattern = self.expect_ident()?;
            self.expect(&TokenKind::In)?;
            let iter = self.parse_expr_no_struct()?;
            let body = self.parse_block()?;
            return Ok(self.located(
                Stmt::For {
                    pattern,
                    iter,
                    body,
                },
                span,
            ));
        }
        if self.eat(&TokenKind::While) {
            let cond = self.parse_expr_no_struct()?;
            let body = self.parse_block()?;
            return Ok(self.located(Stmt::While { cond, body }, span));
        }
        if self.check(&TokenKind::Mut) {
            self.advance();
            let name = self.expect_ident()?;
            let ty = if self.eat(&TokenKind::Colon) {
                Some(self.parse_type()?)
            } else {
                None
            };
            self.expect(&TokenKind::Eq)?;
            let value = self.parse_expr()?;
            return Ok(self.located(
                Stmt::Binding {
                    mut_: true,
                    name,
                    ty,
                    value,
                },
                span,
            ));
        }
        if matches!(self.peek().kind, TokenKind::Ident(_)) && self.check_at(1, &TokenKind::Colon) {
            let name = self.expect_ident()?;
            self.advance();
            let ty = self.parse_type()?;
            self.expect(&TokenKind::Eq)?;
            let value = self.parse_expr()?;
            return Ok(self.located(
                Stmt::Binding {
                    mut_: false,
                    name,
                    ty: Some(ty),
                    value,
                },
                span,
            ));
        }
        if matches!(self.peek().kind, TokenKind::Ident(_)) && self.check_at(1, &TokenKind::Eq) {
            let name = self.expect_ident()?;
            self.advance();
            let value = self.parse_expr()?;
            return Ok(self.located(Stmt::Assign { name, value }, span));
        }
        // One parse only: re-parsing a statement as an expression after trying it as an
        // assignment target doubled the work at every nesting level (exponential time on
        // deeply nested blocks).
        let expr = self.parse_expr()?;
        if self.check(&TokenKind::Eq) && is_assignable_target(&expr) {
            self.advance();
            let target = match expr {
                Expr::Located(inner, _) => *inner,
                other => other,
            };
            let value = self.parse_expr()?;
            // `xs[i] = v` is `xs.set(i, v)`, so lists, arrays and maps share the
            // checks and the lowering of that method.
            let stmt = match target {
                Expr::Index(object, index) => Stmt::Expr(Expr::Call(
                    Box::new(Expr::FieldAccess(object, "set".to_string())),
                    vec![Arg::Positional(*index), Arg::Positional(value)],
                )),
                target => Stmt::FieldAssign { target, value },
            };
            return Ok(self.located(stmt, span));
        }
        if let TokenKind::CompoundEq(op) = self.peek().kind.clone() {
            return self.parse_compound_assignment(expr, op, span);
        }
        Ok(self.located(Stmt::Expr(expr), span))
    }

    /// `x += e` means `x = x + e`. The target is written twice, so it may not contain anything that acts.
    fn parse_compound_assignment(
        &mut self,
        target: Expr,
        op: BinOp,
        span: Span,
    ) -> PResult<LocatedStmt> {
        let is_name = matches!(target.unlocated(), Expr::Ident(_));
        if !is_name && !is_assignable_target(&target) {
            return Err(self.error("only a variable, a field or an element can be assigned"));
        }
        if !repeatable(&target) {
            return Err(self.error(
                "the left side of this assignment calls something; keep that result in a variable first",
            ));
        }
        self.advance();
        let operand = self.parse_expr()?;
        let end = self.previous_span();
        let value = Expr::Located(
            Box::new(Expr::Binary(
                op,
                Box::new(target.clone()),
                Box::new(operand),
            )),
            SourceRange { start: span, end },
        );
        let target = match target {
            Expr::Located(inner, _) => *inner,
            other => other,
        };
        let stmt = match target {
            Expr::Ident(name) => Stmt::Assign { name, value },
            Expr::Index(object, index) => Stmt::Expr(Expr::Call(
                Box::new(Expr::FieldAccess(object, "set".to_string())),
                vec![Arg::Positional(*index), Arg::Positional(value)],
            )),
            target => Stmt::FieldAssign { target, value },
        };
        Ok(self.located(stmt, span))
    }

    pub fn parse_expr(&mut self) -> PResult<Expr> {
        let start = self.current_span();
        let expression = self.parse_or()?;
        let end = self.previous_span();
        Ok(Expr::Located(
            Box::new(expression),
            SourceRange { start, end },
        ))
    }

    fn parse_or(&mut self) -> PResult<Expr> {
        let mut left = self.parse_and()?;
        while self.eat(&TokenKind::Or) {
            let right = self.parse_and()?;
            left = Expr::Binary(BinOp::Or, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn parse_and(&mut self) -> PResult<Expr> {
        let mut left = self.parse_within_approx()?;
        while self.eat(&TokenKind::And) {
            let right = self.parse_within_approx()?;
            left = Expr::Binary(BinOp::And, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn parse_within_approx(&mut self) -> PResult<Expr> {
        let left = self.parse_comparison()?;
        if self.eat(&TokenKind::Within) {
            let range = self.parse_comparison()?;
            return Ok(Expr::Within(Box::new(left), Box::new(range)));
        }
        if self.eat(&TokenKind::Approximately) {
            let target = self.parse_comparison()?;
            self.expect(&TokenKind::Tolerance)?;
            let tol = self.parse_comparison()?;
            return Ok(Expr::Approximately(
                Box::new(left),
                Box::new(target),
                Box::new(tol),
            ));
        }
        Ok(left)
    }

    fn parse_comparison(&mut self) -> PResult<Expr> {
        let mut left = self.parse_range()?;
        loop {
            let op = match self.peek().kind {
                TokenKind::EqEq => BinOp::Eq,
                TokenKind::NotEq => BinOp::NotEq,
                TokenKind::Lt => BinOp::Lt,
                TokenKind::Gt => BinOp::Gt,
                TokenKind::LtEq => BinOp::LtEq,
                TokenKind::GtEq => BinOp::GtEq,
                _ => break,
            };
            self.advance();
            let right = self.parse_range()?;
            left = Expr::Binary(op, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn parse_range(&mut self) -> PResult<Expr> {
        let left = self.parse_as_expr()?;
        let kind = if self.eat(&TokenKind::To) {
            RangeKind::To
        } else if self.eat(&TokenKind::Until) {
            RangeKind::Until
        } else {
            return Ok(left);
        };
        let end = self.parse_as_expr()?;
        let step = if self.eat(&TokenKind::Step) {
            Some(Box::new(self.parse_as_expr()?))
        } else {
            None
        };
        Ok(Expr::Range(Box::new(left), kind, Box::new(end), step))
    }

    fn parse_as_expr(&mut self) -> PResult<Expr> {
        let mut left = self.parse_additive()?;
        while self.eat(&TokenKind::As) {
            let unit = match self.peek().kind.clone() {
                TokenKind::Ident(first) if crate::types::unit_info(&first).is_some() => {
                    // `v as km/h`, `a as m/s^2`: a compound unit on one line.
                    let line = self.peek().line;
                    self.advance();
                    let mut unit = first;
                    self.unit_exponent(&mut unit, line)?;
                    self.unit_tail(&mut unit, line)?;
                    Expr::Ident(unit)
                }
                TokenKind::Ident(name) if is_numeric_type(&name) => {
                    // `n as Float / 2.0` converts and goes on: a number's type is not a unit such as `m/s`.
                    self.advance();
                    let converted = Expr::As(Box::new(left), Box::new(Expr::Ident(name)));
                    let factor = self.continue_multiplicative(converted, true)?;
                    left = self.continue_additive(factor, true)?;
                    continue;
                }
                _ => self.parse_multiplicative()?,
            };
            left = Expr::As(Box::new(left), Box::new(unit));
        }
        Ok(left)
    }

    fn parse_additive(&mut self) -> PResult<Expr> {
        let left = self.parse_multiplicative()?;
        self.continue_additive(left, false)
    }

    /// The rest of a sum after its first term. After a numeric conversion (`converting`), a conversion written
    /// on a later operand belongs to that operand: `a as Float / b as Float` divides two floats.
    fn continue_additive(&mut self, mut left: Expr, converting: bool) -> PResult<Expr> {
        loop {
            let op = match self.peek().kind {
                TokenKind::Plus => BinOp::Add,
                TokenKind::Minus if !self.newline_breaks_statement() => BinOp::Sub,
                _ => break,
            };
            self.advance();
            let first = self.parse_factor(converting)?;
            let right = self.continue_multiplicative(first, converting)?;
            left = Expr::Binary(op, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn parse_multiplicative(&mut self) -> PResult<Expr> {
        let left = self.parse_unary()?;
        self.continue_multiplicative(left, false)
    }

    fn parse_factor(&mut self, converting: bool) -> PResult<Expr> {
        let mut factor = self.parse_unary()?;
        while converting && self.check(&TokenKind::As) {
            let Some(TokenKind::Ident(name)) =
                self.tokens.get(self.pos + 1).map(|t| t.kind.clone())
            else {
                break;
            };
            if !is_numeric_type(&name) {
                break;
            }
            self.advance();
            self.advance();
            factor = Expr::As(Box::new(factor), Box::new(Expr::Ident(name)));
        }
        Ok(factor)
    }

    fn continue_multiplicative(&mut self, mut left: Expr, converting: bool) -> PResult<Expr> {
        loop {
            let op = match self.peek().kind {
                TokenKind::Star => BinOp::Mul,
                TokenKind::Slash => BinOp::Div,
                TokenKind::Percent => BinOp::Rem,
                TokenKind::At => {
                    // `a @ b` is `a.matmul(b)`: no new AST node, so every later stage already handles it.
                    self.advance();
                    let right = self.parse_factor(converting)?;
                    left = Expr::Call(
                        Box::new(Expr::FieldAccess(Box::new(left), "matmul".to_string())),
                        vec![Arg::Positional(right)],
                    );
                    continue;
                }
                _ => break,
            };
            self.advance();
            let right = self.parse_factor(converting)?;
            left = Expr::Binary(op, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn parse_unary(&mut self) -> PResult<Expr> {
        if self.eat(&TokenKind::Minus) {
            return Ok(Expr::Unary(UnaryOp::Neg, Box::new(self.parse_unary()?)));
        }
        if self.eat(&TokenKind::Not) {
            return Ok(Expr::Unary(UnaryOp::Not, Box::new(self.parse_unary()?)));
        }
        self.parse_postfix()
    }

    fn parse_postfix(&mut self) -> PResult<Expr> {
        let mut expr = self.parse_primary()?;
        loop {
            if self.eat(&TokenKind::Dot) {
                // `q.unit()`: the reserved word is only a declaration keyword,
                // so it is a valid member name after '.'.
                let field = if self.eat(&TokenKind::Unit) {
                    "unit".to_string()
                } else {
                    self.expect_ident()?
                };
                // `geometry.Shape { side: 3 }`
                if let Expr::Ident(module) = expr.unlocated() {
                    if !self.no_struct_literal
                        && self.check(&TokenKind::LBrace)
                        && self.looks_like_record_literal()
                    {
                        let name = format!("{module}.{field}");
                        expr = self.parse_record_literal(name)?;
                        continue;
                    }
                }
                expr = Expr::FieldAccess(Box::new(expr), field);
            } else if self.check(&TokenKind::Lt) && !self.newline_breaks_statement() {
                let checkpoint = self.pos;
                let type_args = match self.parse_type_args() {
                    Ok(type_args)
                        if !self.no_struct_literal
                            && self.check(&TokenKind::LBrace)
                            && self.looks_like_record_literal() =>
                    {
                        let name = match expr.unlocated() {
                            Expr::FieldAccess(module, name) => match module.unlocated() {
                                Expr::Ident(module) => Some(format!("{module}.{name}")),
                                _ => None,
                            },
                            _ => None,
                        };
                        let Some(name) = name else {
                            self.pos = checkpoint;
                            break;
                        };
                        expr = self.parse_generic_record_literal(name, type_args)?;
                        continue;
                    }
                    Ok(type_args) if self.check(&TokenKind::LParen) => type_args,
                    _ => {
                        self.pos = checkpoint;
                        break;
                    }
                };
                let args = self.parse_call_args()?;
                expr = Expr::GenericCall(Box::new(expr), type_args, args);
            } else if self.check(&TokenKind::LParen) && !self.newline_breaks_statement() {
                // The checker tells the interpreter by position what the sum of an empty list is.
                if matches!(&expr, Expr::FieldAccess(_, method) if method == "sum") {
                    let start = self.previous_span();
                    let end = self.current_span();
                    expr = Expr::Located(Box::new(expr), SourceRange { start, end });
                }
                let mut args = self.parse_call_args()?;
                // `Ok()` holds nothing, as `Ok(())` does: a function that only can fail returns it.
                if args.is_empty() && matches!(expr.unlocated(), Expr::Ident(name) if name == "Ok")
                {
                    args.push(Arg::Positional(nothing()));
                }
                expr = Expr::Call(Box::new(expr), args);
            } else if self.check(&TokenKind::LBracket) && !self.newline_breaks_statement() {
                self.advance();
                let index = self.enclosed(Self::parse_expr)?;
                self.expect(&TokenKind::RBracket)?;
                expr = Expr::Index(Box::new(expr), Box::new(index));
            } else {
                break;
            }
        }
        Ok(expr)
    }

    fn parse_type_args(&mut self) -> PResult<Vec<Type>> {
        self.expect(&TokenKind::Lt)?;
        let mut args = Vec::new();
        loop {
            args.push(self.parse_type()?);
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::Gt)?;
        Ok(args)
    }

    fn parse_call_args(&mut self) -> PResult<Vec<Arg>> {
        self.expect(&TokenKind::LParen)?;
        let mut args = Vec::new();
        if !self.check(&TokenKind::RParen) {
            loop {
                if matches!(self.peek().kind, TokenKind::Ident(_))
                    && self.check_at(1, &TokenKind::Colon)
                {
                    let name = self.expect_ident()?;
                    self.advance();
                    args.push(Arg::Named(name, self.enclosed(Self::parse_expr)?));
                } else {
                    args.push(Arg::Positional(self.enclosed(Self::parse_expr)?));
                }
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
        }
        self.expect(&TokenKind::RParen)?;
        if !self.no_struct_literal && self.check(&TokenKind::LBrace) {
            let lambda = self.parse_trailing_closure()?;
            args.push(Arg::Positional(lambda));
        }
        Ok(args)
    }

    fn parse_trailing_closure(&mut self) -> PResult<Expr> {
        self.expect(&TokenKind::LBrace)?;
        let saved_depth = self.paren_depth;
        self.paren_depth = 0;
        let mut params = Vec::new();
        if matches!(self.peek().kind, TokenKind::Ident(_)) {
            let checkpoint = self.pos;
            let name = self.expect_ident()?;
            if self.eat(&TokenKind::Arrow) {
                params.push(name);
            } else {
                self.pos = checkpoint;
            }
        }
        let mut stmts = Vec::new();
        let mut tail = None;
        while !self.check(&TokenKind::RBrace) {
            let stmt = self.parse_statement()?;
            if self.check(&TokenKind::RBrace) {
                if let Stmt::Expr(e) = &stmt.stmt {
                    tail = Some(Box::new(e.clone()));
                    break;
                }
            }
            stmts.push(stmt);
        }
        self.paren_depth = saved_depth;
        self.expect(&TokenKind::RBrace)?;
        Ok(Expr::Lambda(params, Block { stmts, tail }))
    }

    fn parse_primary(&mut self) -> PResult<Expr> {
        match self.peek().kind.clone() {
            TokenKind::IntLiteral(n) => {
                // Located, so a context that fixes the literal's type can name this exact node.
                let start = self.current_span();
                self.advance();
                let end = self.previous_span();
                self.maybe_unit_literal(Expr::Located(
                    Box::new(Expr::IntLiteral(n)),
                    SourceRange { start, end },
                ))
            }
            TokenKind::SizedIntLiteral(n, kind) => {
                self.advance();
                Ok(Expr::SizedIntLiteral(n, kind))
            }
            TokenKind::FloatLiteral(f) => {
                let start = self.current_span();
                self.advance();
                let end = self.previous_span();
                self.maybe_unit_literal(Expr::Located(
                    Box::new(Expr::FloatLiteral(f)),
                    SourceRange { start, end },
                ))
            }
            TokenKind::Float32Literal(f) => {
                self.advance();
                Ok(Expr::Float32Literal(f))
            }
            TokenKind::StringLiteral(s) => {
                self.advance();
                Ok(Expr::StringLiteral(s))
            }
            TokenKind::CharLiteral(c) => {
                self.advance();
                Ok(Expr::CharLiteral(c))
            }
            TokenKind::True => {
                self.advance();
                Ok(Expr::BoolLiteral(true))
            }
            TokenKind::False => {
                self.advance();
                Ok(Expr::BoolLiteral(false))
            }
            TokenKind::Ident(name) => {
                self.advance();
                if matches!(name.as_str(), "List" | "Map" | "Set") && self.check(&TokenKind::Lt) {
                    self.advance();
                    let mut type_args = Vec::new();
                    loop {
                        type_args.push(self.parse_type()?);
                        if !self.eat(&TokenKind::Comma) {
                            break;
                        }
                    }
                    self.expect(&TokenKind::Gt)?;
                    self.expect(&TokenKind::LParen)?;
                    self.expect(&TokenKind::RParen)?;
                    return Ok(Expr::EmptyCollection(name, type_args));
                }
                if !self.no_struct_literal && self.check(&TokenKind::Lt) {
                    let checkpoint = self.pos;
                    if let Ok(type_args) = self.parse_type_args() {
                        if self.check(&TokenKind::LBrace) && self.looks_like_record_literal() {
                            return self.parse_generic_record_literal(name, type_args);
                        }
                    }
                    self.pos = checkpoint;
                }
                if !self.no_struct_literal
                    && self.check(&TokenKind::LBrace)
                    && self.looks_like_record_literal()
                {
                    self.parse_record_literal(name)
                } else {
                    Ok(Expr::Ident(name))
                }
            }
            TokenKind::SelfLower => {
                self.advance();
                Ok(Expr::Ident("self".to_string()))
            }
            TokenKind::LParen => {
                self.advance();
                if self.eat(&TokenKind::RParen) {
                    return Ok(nothing());
                }
                let inner = self.enclosed(Self::parse_expr)?;
                self.expect(&TokenKind::RParen)?;
                Ok(inner)
            }
            TokenKind::LBracket => self.enclosed(Self::parse_bracket_literal),
            TokenKind::LBrace => {
                self.advance();
                if self.eat(&TokenKind::RBrace) {
                    return Ok(Expr::Block(Block {
                        stmts: vec![],
                        tail: None,
                    }));
                }
                let mut items = vec![self.parse_expr()?];
                while self.eat(&TokenKind::Comma) {
                    if self.check(&TokenKind::RBrace) {
                        break;
                    }
                    items.push(self.parse_expr()?);
                }
                self.expect(&TokenKind::RBrace)?;
                Ok(Expr::SetLiteral(items))
            }
            TokenKind::If => self.parse_if_expr(),
            TokenKind::Match => self.parse_match_expr(),
            TokenKind::Spawn => {
                self.advance();
                Ok(Expr::Spawn(self.parse_block()?))
            }
            TokenKind::SpawnScope => {
                self.advance();
                Ok(Expr::SpawnScope(self.parse_block()?))
            }
            TokenKind::Channel => {
                self.advance();
                self.expect(&TokenKind::Lt)?;
                let ty = self.parse_type()?;
                self.expect(&TokenKind::Gt)?;
                let args = self.parse_call_args()?;
                let capacity = args.into_iter().find_map(|a| match a {
                    Arg::Named(name, e) if name == "capacity" => Some(Box::new(e)),
                    _ => None,
                });
                Ok(Expr::Channel(ty, capacity))
            }
            TokenKind::Loop => {
                self.advance();
                Ok(Expr::Loop(self.parse_block()?))
            }
            TokenKind::Fn => {
                self.advance();
                self.expect(&TokenKind::LParen)?;
                let mut params = Vec::new();
                if !self.check(&TokenKind::RParen) {
                    loop {
                        params.push(self.expect_ident()?);
                        if !self.eat(&TokenKind::Comma) {
                            break;
                        }
                    }
                }
                self.expect(&TokenKind::RParen)?;
                let body = self.parse_block()?;
                Ok(Expr::Lambda(params, body))
            }
            TokenKind::Try => {
                self.advance();
                let inner = self.parse_expr()?;
                let handler = if self.eat(&TokenKind::Catch) {
                    Some(Box::new(self.parse_primary()?))
                } else {
                    None
                };
                Ok(Expr::Try(Box::new(inner), handler))
            }
            _ => Err(self.error(&format!("expected an expression, found {}", self.found()))),
        }
    }

    fn parse_bracket_literal(&mut self) -> PResult<Expr> {
        self.expect(&TokenKind::LBracket)?;
        if self.eat(&TokenKind::RBracket) {
            return Ok(Expr::ListLiteral(vec![]));
        }
        let first = self.parse_expr()?;
        if self.eat(&TokenKind::Colon) {
            let first_value = self.parse_expr()?;
            let mut pairs = vec![(first, first_value)];
            while self.eat(&TokenKind::Comma) {
                if self.check(&TokenKind::RBracket) {
                    break;
                }
                let k = self.parse_expr()?;
                self.expect(&TokenKind::Colon)?;
                let v = self.parse_expr()?;
                pairs.push((k, v));
            }
            self.expect(&TokenKind::RBracket)?;
            return Ok(Expr::MapLiteral(pairs));
        }
        let mut items = vec![first];
        while self.eat(&TokenKind::Comma) {
            if self.check(&TokenKind::RBracket) {
                break;
            }
            items.push(self.parse_expr()?);
        }
        self.expect(&TokenKind::RBracket)?;
        Ok(Expr::ListLiteral(items))
    }

    fn parse_if_expr(&mut self) -> PResult<Expr> {
        self.expect(&TokenKind::If)?;
        let cond = self.parse_expr_no_struct()?;
        let then_block = self.parse_block()?;
        let else_block = if self.eat(&TokenKind::Else) {
            if self.check(&TokenKind::If) {
                let nested = self.parse_if_expr()?;
                Some(Block {
                    stmts: vec![],
                    tail: Some(Box::new(nested)),
                })
            } else {
                Some(self.parse_block()?)
            }
        } else {
            None
        };
        Ok(Expr::If(Box::new(cond), then_block, else_block))
    }

    fn looks_like_record_literal(&self) -> bool {
        // `Config { }` takes the default of every field.
        self.check_at(1, &TokenKind::RBrace)
            || matches!(self.peek_at(1).kind, TokenKind::Ident(_))
                && self.check_at(2, &TokenKind::Colon)
    }

    fn parse_record_literal(&mut self, name: String) -> PResult<Expr> {
        self.expect(&TokenKind::LBrace)?;
        let fields = self.parse_record_fields()?;
        Ok(Expr::RecordLiteral(name, fields))
    }

    fn parse_generic_record_literal(
        &mut self,
        name: String,
        type_args: Vec<Type>,
    ) -> PResult<Expr> {
        self.expect(&TokenKind::LBrace)?;
        let fields = self.parse_record_fields()?;
        Ok(Expr::GenericRecordLiteral(name, type_args, fields))
    }

    fn parse_record_fields(&mut self) -> PResult<Vec<(String, Expr)>> {
        let mut fields = Vec::new();
        while !self.check(&TokenKind::RBrace) {
            let fname = self.expect_ident()?;
            self.expect(&TokenKind::Colon)?;
            let value = self.parse_expr()?;
            fields.push((fname, value));
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::RBrace)?;
        Ok(fields)
    }

    fn parse_match_expr(&mut self) -> PResult<Expr> {
        self.expect(&TokenKind::Match)?;
        let scrutinee = self.parse_expr_no_struct()?;
        self.expect(&TokenKind::LBrace)?;
        let mut arms = Vec::new();
        while !self.check(&TokenKind::RBrace) {
            let pattern = self.parse_pattern()?;
            let guard = if self.eat(&TokenKind::If) {
                Some(self.parse_expr()?)
            } else {
                None
            };
            self.expect(&TokenKind::FatArrow)?;
            let body = if self.check(&TokenKind::LBrace) {
                self.parse_block()?
            } else {
                // `None => break` and `Add => total += n` are arms too.
                let statement = self.parse_statement()?;
                match statement.stmt {
                    Stmt::Expr(e) => Block {
                        stmts: vec![],
                        tail: Some(Box::new(e)),
                    },
                    _ => Block {
                        stmts: vec![statement],
                        tail: None,
                    },
                }
            };
            arms.push(MatchArm {
                pattern,
                guard,
                body,
            });
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::RBrace)?;
        Ok(Expr::Match(Box::new(scrutinee), arms))
    }

    /// A literal in a pattern, with its sign.
    fn parse_pattern_literal(&mut self) -> PResult<Expr> {
        if !self.eat(&TokenKind::Minus) {
            return self.parse_primary();
        }
        if !matches!(
            self.peek().kind,
            TokenKind::IntLiteral(_)
                | TokenKind::SizedIntLiteral(..)
                | TokenKind::FloatLiteral(_)
                | TokenKind::Float32Literal(_)
        ) {
            return Err(self.error("expected a number after '-' in a pattern"));
        }
        let literal = self.parse_primary()?;
        Ok(Expr::Unary(UnaryOp::Neg, Box::new(literal)))
    }

    fn parse_pattern(&mut self) -> PResult<Pattern> {
        if self.eat(&TokenKind::Underscore) {
            return Ok(Pattern::Wildcard);
        }
        match self.peek().kind.clone() {
            TokenKind::IntLiteral(_)
            | TokenKind::SizedIntLiteral(..)
            | TokenKind::FloatLiteral(_)
            | TokenKind::Float32Literal(_)
            | TokenKind::StringLiteral(_)
            | TokenKind::CharLiteral(_)
            | TokenKind::True
            | TokenKind::False
            | TokenKind::Minus => {
                let lit = self.parse_pattern_literal()?;
                if self.eat(&TokenKind::To) {
                    let end = self.parse_pattern_literal()?;
                    Ok(Pattern::Range(lit, RangeKind::To, end))
                } else if self.eat(&TokenKind::Until) {
                    let end = self.parse_pattern_literal()?;
                    Ok(Pattern::Range(lit, RangeKind::Until, end))
                } else {
                    Ok(Pattern::Literal(lit))
                }
            }
            TokenKind::Ident(name) => {
                self.advance();
                if self.check(&TokenKind::LParen) {
                    self.parse_variant_pattern(name)
                } else {
                    Ok(Pattern::Ident(name))
                }
            }
            _ => Err(self.error(&format!("expected a pattern, found {}", self.found()))),
        }
    }

    fn parse_variant_pattern(&mut self, name: String) -> PResult<Pattern> {
        self.expect(&TokenKind::LParen)?;
        let mut fields = Vec::new();
        if !self.check(&TokenKind::RParen) {
            loop {
                let position = fields.len();
                if self.check(&TokenKind::Underscore)
                    || matches!(
                        self.peek().kind,
                        TokenKind::IntLiteral(_)
                            | TokenKind::SizedIntLiteral(..)
                            | TokenKind::FloatLiteral(_)
                            | TokenKind::Float32Literal(_)
                            | TokenKind::StringLiteral(_)
                            | TokenKind::CharLiteral(_)
                            | TokenKind::True
                            | TokenKind::False
                            | TokenKind::Minus
                    )
                {
                    fields.push((format!("@{position}"), self.parse_pattern()?));
                } else {
                    let field_name = self.expect_ident()?;
                    let sub = if self.eat(&TokenKind::Colon) {
                        self.parse_pattern()?
                    } else if self.check(&TokenKind::LParen) {
                        // `Some(Ok(value))`: the identifier is itself the
                        // nested constructor name.
                        self.parse_variant_pattern(field_name.clone())?
                    } else {
                        // The short form `Circle(radius)` is resolved against
                        // the declared field name by the checker/interpreter.
                        Pattern::Ident(field_name.clone())
                    };
                    fields.push((field_name, sub));
                }
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
        }
        self.expect(&TokenKind::RParen)?;
        Ok(Pattern::Variant(name, fields))
    }

    fn maybe_unit_literal(&mut self, number: Expr) -> PResult<Expr> {
        let number_line = self.tokens[self.pos - 1].line;
        if !matches!(self.peek().kind, TokenKind::Ident(_)) || self.peek().line != number_line {
            return Ok(number);
        }
        let mut unit = self.expect_ident()?;
        self.unit_exponent(&mut unit, number_line)?;
        self.unit_tail(&mut unit, number_line)?;
        Ok(Expr::UnitLiteral(Box::new(number), unit))
    }

    /// `^2` / `^-1` right after a unit atom on the same line.
    fn unit_exponent(&mut self, unit: &mut String, line: usize) -> PResult<()> {
        if self.check(&TokenKind::Caret) && self.peek().line == line {
            self.advance();
            let negative = self.eat(&TokenKind::Minus);
            let exp = self.expect_int()?;
            unit.push('^');
            if negative {
                unit.push('-');
            }
            unit.push_str(&exp.to_string());
        }
        Ok(())
    }

    /// `*atom` / `/atom` continuations of a unit. Only known unit symbols are
    /// absorbed, so `5 m / t` still divides by the variable `t`.
    fn unit_tail(&mut self, unit: &mut String, line: usize) -> PResult<()> {
        loop {
            let op = match self.peek().kind {
                TokenKind::Star => "*",
                TokenKind::Slash => "/",
                _ => break,
            };
            let is_unit = matches!(&self.peek_at(1).kind, TokenKind::Ident(atom) if crate::types::unit_info(atom).is_some());
            if !is_unit || self.peek().line != line || self.peek_at(1).line != line {
                break;
            }
            self.advance();
            let atom = self.expect_ident()?;
            unit.push_str(op);
            unit.push_str(&atom);
            self.unit_exponent(unit, line)?;
        }
        Ok(())
    }

    fn peek(&self) -> &Token {
        &self.tokens[self.pos]
    }

    fn current_span(&self) -> Span {
        Span {
            line: self.peek().line,
            col: self.peek().col,
        }
    }

    fn previous_span(&self) -> Span {
        let tok = self
            .tokens
            .get(self.pos.saturating_sub(1))
            .unwrap_or_else(|| self.peek());
        Span {
            line: tok.line,
            col: tok.col + tok.lexeme.chars().count(),
        }
    }

    fn located(&self, stmt: Stmt, span: Span) -> LocatedStmt {
        LocatedStmt { stmt, span }
    }

    fn peek_at(&self, offset: usize) -> &Token {
        self.tokens
            .get(self.pos + offset)
            .unwrap_or(&self.tokens[self.tokens.len() - 1])
    }

    fn advance(&mut self) -> &Token {
        match self.tokens[self.pos].kind {
            TokenKind::LParen | TokenKind::LBracket => self.paren_depth += 1,
            TokenKind::RParen | TokenKind::RBracket => {
                self.paren_depth = self.paren_depth.saturating_sub(1)
            }
            _ => {}
        }
        let tok = &self.tokens[self.pos];
        if !matches!(tok.kind, TokenKind::Eof) {
            self.pos += 1;
        }
        tok
    }

    /// Un salto de línea termina una sentencia solo para los operadores
    /// genuinamente ambiguos ('-', '(' de llamada, '[' de índice) y solo
    /// a nivel de sentencia — dentro de un '(' o '[' ya abierto, nunca importa
    /// (documento de referencia: decisión "saltos de línea significativos").
    fn newline_breaks_statement(&self) -> bool {
        self.paren_depth == 0 && self.peek().newline_before
    }

    fn check(&self, kind: &TokenKind) -> bool {
        std::mem::discriminant(&self.peek().kind) == std::mem::discriminant(kind)
    }

    fn check_at(&self, offset: usize, kind: &TokenKind) -> bool {
        std::mem::discriminant(&self.peek_at(offset).kind) == std::mem::discriminant(kind)
    }

    fn eat(&mut self, kind: &TokenKind) -> bool {
        if self.check(kind) {
            self.advance();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, kind: &TokenKind) -> PResult<&Token> {
        if self.check(kind) {
            Ok(self.advance())
        } else {
            Err(self.error(&format!(
                "expected {}, found {}",
                kind.describe(),
                self.found()
            )))
        }
    }

    fn expect_ident(&mut self) -> PResult<String> {
        match self.peek().kind.clone() {
            TokenKind::Ident(name) => {
                self.advance();
                Ok(name)
            }
            _ => Err(self.error(&format!("expected a name, found {}", self.found()))),
        }
    }

    fn expect_int(&mut self) -> PResult<i64> {
        match self.peek().kind.clone() {
            TokenKind::IntLiteral(n) => {
                self.advance();
                Ok(n)
            }
            _ => Err(self.error(&format!("expected a whole number, found {}", self.found()))),
        }
    }

    /// The token that is here, as the program writes it.
    fn found(&self) -> String {
        match &self.peek().kind {
            TokenKind::Ident(name) => format!("'{name}'"),
            TokenKind::CompoundEq(_) => format!("'{}'", self.peek().lexeme),
            kind => kind.describe(),
        }
    }

    /// What to write instead, for the mistakes that come from other languages and for a bracket that is not closed.
    /// The parser stands where it found the error, in the declaration that starts at `start`.
    fn hint(&self, start: usize, message: &str) -> Option<String> {
        use TokenKind::*;
        let back = |n: usize| self.pos.checked_sub(n).map(|i| &self.tokens[i].kind);
        let here = &self.peek().kind;
        let after = self.tokens.get(self.pos + 1).map(|token| &token.kind);
        if message.starts_with("expected a top-level item") {
            return match here {
                Ident(word) => match word.as_str() {
                    "def" | "func" | "function" | "fun" => Some("A function is 'fn name(x: Int) -> Int { ... }'."),
                    "struct" | "class" | "type" | "interface" => {
                        Some("A type with fields is 'record Name { ... }', and an interface is 'trait Name { ... }'.")
                    }
                    "from" | "use" | "using" | "include" => Some("A module is used with 'import name'."),
                    _ => Some("Statements go inside a function, such as 'fn main() -> Void { ... }'."),
                }
                .map(str::to_string),
                RBrace => Some("There is a '}' too many before this.".to_string()),
                _ => None,
            };
        }
        if matches!((here, after), (Amp, Some(Amp)) | (Pipe, Some(Pipe))) {
            return Some("Conditions are joined with 'and' and 'or'.".to_string());
        }
        if message.starts_with("expected '=>'") && *here == Pipe {
            return Some("Each pattern has its own arm.".to_string());
        }
        if *here == Dot && back(1) == Some(&Dot) {
            return Some("A range is 'a until b' (without b) or 'a to b' (with b).".to_string());
        }
        if *here == Colon && back(1) == Some(&LBracket) && after == Some(&RBracket) {
            return Some("An empty map is 'Map<String, Int>()', with its types.".to_string());
        }
        if message.starts_with("expected a name") && *here == Mut {
            return Some(
                "A parameter is not 'mut'. To change it, write 'mut other = name' in the body: a list, map or record changes for the caller too."
                    .to_string(),
            );
        }
        let word = &self.peek().lexeme;
        if message.starts_with("expected a name")
            && *here != Mut
            && crate::lexer::keyword_from_str(word).is_some()
        {
            return Some(format!(
                "'{word}' is a word of the language: use another name."
            ));
        }
        if message.starts_with("expected a name") && *here == LParen && back(1) == Some(&For) {
            return Some(
                "There are no tuples: go over the positions with 'for i in 0 until items.length()'."
                    .to_string(),
            );
        }
        if matches!(here, Eq) && message.starts_with("expected '{'") {
            return Some(
                "An 'if' takes a condition, '==' compares, and a pattern goes in a 'match'."
                    .to_string(),
            );
        }
        if matches!(here, Amp | Pipe) {
            return Some("Conditions are joined with 'and' and 'or'.".to_string());
        }
        let twice =
            |sign: TokenKind| back(1) == Some(&sign) && (*here == sign || back(2) == Some(&sign));
        if twice(Plus) || twice(Minus) {
            return Some("Write 'x += 1' or 'x -= 1'.".to_string());
        }
        if matches!(here, FatArrow) {
            return Some("A function without a name is 'fn(x) { ... }'.".to_string());
        }
        if message.starts_with("expected '->'") {
            return Some(
                "A function says what it returns: '-> Void' when it returns nothing.".to_string(),
            );
        }
        let open = self.open_bracket(start)?;
        let token = &self.tokens[open];
        let before = open.checked_sub(1).map(|i| &self.tokens[i].kind);
        if token.kind == LParen && *here == Colon && before == Some(&Fn) {
            return Some(
                "The parameters of a function without a name have no types: 'fn(x) { ... }'."
                    .to_string(),
            );
        }
        if token.kind == LParen && *here == Comma {
            return Some("There are no tuples: use a record.".to_string());
        }
        // The declaration or expression that the bracket belongs to.
        let owner = self.tokens[start..open]
            .iter()
            .rev()
            .map(|token| &token.kind)
            .find(|kind| matches!(kind, Record | Enum | Match | Fn | LBrace));
        if token.kind == LBrace && *here == Comma && matches!(owner, Some(Record | Enum)) {
            return Some("Each field or variant goes on its own line, without commas.".to_string());
        }
        if token.kind == LBrace
            && owner == Some(&Match)
            && message.starts_with("expected '}'")
            && *here != Eof
        {
            return Some("The arms of a 'match' are separated by commas.".to_string());
        }
        if *here == LBrace && owner == Some(&Enum) && message.starts_with("expected a name") {
            return Some(
                "The fields of a variant go in parentheses: 'Done(code: Int)'.".to_string(),
            );
        }
        let closes = match token.kind {
            LParen => RParen,
            LBracket => RBracket,
            _ => RBrace,
        };
        // A named function inside a block: the one before it is not closed, or it is meant to be a value.
        let nested = message.starts_with("expected '('") && back(1) == Some(&Fn);
        if nested && self.tokens[self.pos - 1].col > 1 {
            return Some(
                "A function inside another is a value: 'name = fn(x) { ... }'.".to_string(),
            );
        }
        let waiting = nested || message.starts_with(&format!("expected {},", closes.describe()));
        let wrong_close = matches!(here, Eof | RParen | RBracket | RBrace) && *here != closes;
        if (waiting || wrong_close) && token.line != self.peek().line {
            return Some(format!(
                "The {} at line {}, column {} is not closed.",
                token.kind.describe(),
                token.line,
                token.col
            ));
        }
        None
    }

    /// The column where the line of a token starts.
    fn line_indent(&self, index: usize) -> usize {
        let line = self.tokens[index].line;
        self.tokens[..=index]
            .iter()
            .rev()
            .take_while(|token| token.line == line)
            .last()
            .map_or(1, |token| token.col)
    }

    /// The last bracket that is open here, in the declaration that starts at `start`.
    fn open_bracket(&self, start: usize) -> Option<usize> {
        let mut open = Vec::new();
        for (i, token) in self.tokens[start..self.pos].iter().enumerate() {
            match token.kind {
                TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace => open.push(start + i),
                TokenKind::RParen | TokenKind::RBracket | TokenKind::RBrace => {
                    // A '}' further left than the line of its '{' closes an outer block: the inner one is open.
                    if let Some(opened) = open.pop() {
                        if token.kind == TokenKind::RBrace
                            && token.newline_before
                            && token.col < self.line_indent(opened)
                        {
                            return Some(opened);
                        }
                    }
                }
                _ => {}
            }
        }
        open.pop()
    }

    fn error(&self, message: &str) -> ParseError {
        let tok = self.peek();
        ParseError {
            message: message.to_string(),
            line: tok.line,
            col: tok.col,
        }
    }
}

/// Whether evaluating the expression twice is the same as once.
fn repeatable(expr: &Expr) -> bool {
    match expr {
        Expr::Located(inner, _) | Expr::FieldAccess(inner, _) | Expr::Unary(_, inner) => {
            repeatable(inner)
        }
        Expr::Index(left, right) | Expr::Binary(_, left, right) => {
            repeatable(left) && repeatable(right)
        }
        Expr::Ident(_)
        | Expr::IntLiteral(_)
        | Expr::StringLiteral(_)
        | Expr::CharLiteral(_)
        | Expr::BoolLiteral(_) => true,
        _ => false,
    }
}

fn is_assignable_target(expr: &Expr) -> bool {
    match expr {
        Expr::Located(inner, _) => is_assignable_target(inner),
        Expr::FieldAccess(..) | Expr::Index(..) => true,
        _ => false,
    }
}
