//! The names and fields of the interpreter's records and enums.
//!
//! A program has few distinct names but creates many values, so every value shares one copy of each name instead of
//! holding its own.

use super::{NameMap, Value};
use crate::ast::Type;
use std::cell::RefCell;
use std::fmt;
use std::rc::Rc;

/// The name of a type, a variant, a field or a variable. Cloning one does not allocate. There is one copy of each text,
/// so two names are equal exactly when they are the same copy.
#[derive(Clone, Eq)]
pub struct Name(Rc<Box<str>>);

thread_local! {
    static NAMES: RefCell<NameMap<Box<str>, Name>> = RefCell::new(NameMap::default());
}

impl Name {
    pub fn of(text: &str) -> Name {
        NAMES.with(|names| {
            let mut names = names.borrow_mut();
            if let Some(name) = names.get(text) {
                return name.clone();
            }
            let name = Name(Rc::new(Box::from(text)));
            names.insert(Box::from(text), name.clone());
            name
        })
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::ops::Deref for Name {
    type Target = str;
    fn deref(&self) -> &str {
        &self.0
    }
}

impl PartialEq for Name {
    fn eq(&self, other: &Name) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl PartialEq<str> for Name {
    fn eq(&self, other: &str) -> bool {
        self.as_str() == other
    }
}

impl PartialEq<&str> for Name {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl PartialEq<String> for Name {
    fn eq(&self, other: &String) -> bool {
        self.as_str() == other.as_str()
    }
}

impl fmt::Display for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The fields of an enum value, in the order they were given; positional ones are named `0`, `1`, … They never change
/// after the value is made, so its copies share them.
#[derive(Clone, Default)]
pub struct Fields(Option<Rc<Vec<(Name, Value)>>>);

impl Fields {
    pub fn new(fields: Vec<(Name, Value)>) -> Fields {
        Fields((!fields.is_empty()).then(|| Rc::new(fields)))
    }

    /// The one positional field of `Some`, `Ok` and `Err`.
    pub fn single(value: Value) -> Fields {
        Fields::new(vec![(Name::of("0"), value)])
    }

    pub fn iter(&self) -> impl Iterator<Item = &(Name, Value)> {
        self.0.iter().flat_map(|fields| fields.iter())
    }

    pub fn as_slice(&self) -> &[(Name, Value)] {
        self.0.as_ref().map_or(&[], |fields| fields.as_slice())
    }

    pub fn len(&self) -> usize {
        self.0.as_ref().map_or(0, |fields| fields.len())
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_none()
    }

    pub fn get(&self, name: &str) -> Option<&Value> {
        self.iter()
            .find(|(field, _)| field == name)
            .map(|(_, value)| value)
    }
}

/// The type arguments of a generic enum value; most values have none.
#[derive(Clone, Default)]
pub struct TypeArgs(Option<Rc<Vec<Type>>>);

impl TypeArgs {
    pub fn new(args: Vec<Type>) -> TypeArgs {
        TypeArgs((!args.is_empty()).then(|| Rc::new(args)))
    }

    pub fn to_vec(&self) -> Vec<Type> {
        self.0
            .as_ref()
            .map_or_else(Vec::new, |args| (**args).clone())
    }
}
