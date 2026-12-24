//! The types of values (ADR 0044, spec issue 403): one list, for MU attributes, the parameters of
//! code, what observers give and every other value a user or an agent can set. It is defined
//! here because every other crate builds on the engine (ADR 0009). The run never asks for a type:
//! types are checked as a model is loaded or changed, at no cost during a run.
//!
//! A type says what a value has to be, not how it is given: a `Time` may be a fixed value, a
//! line's or a function's answer.

/// The name of the enum of an object's states, one of crabsim's own.
pub const STATE: &str = "State";

/// crabsim's own enums, which `Type::read` knows by name.
const OWN_ENUMS: [&str; 1] = [STATE];

/// What a value has to be. Written, by `Display`, and read, by `Type::read`, as `Int`,
/// `Object<Station>` or `List<Time>`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Type {
    /// A whole number.
    Int,
    /// A number.
    Float,
    Bool,
    /// Text.
    String,
    /// One word of a fixed list, the enum of this name: crabsim's own, such as `STATE`, or the
    /// user's. The list is kept where the enum is defined.
    Enum(String),
    /// A length of simulation time.
    Time,
    /// In metres.
    Length,
    /// In metres a second.
    Speed,
    /// A part of a whole, 1 being all of it, written as `97%`.
    Share,
    /// In degrees.
    Angle,
    /// An object of the model, of this class or one derived from it if one is named.
    Object(Option<String>),
    /// A class of the model, this one or one derived from it if one is named.
    Class(Option<String>),
    /// A function of a code module.
    Function,
    /// Values of one type, in order.
    List(Box<Type>),
    /// Rows of typed columns.
    Table,
}

impl Type {
    /// An object's state: the enum `STATE`.
    pub fn state() -> Type {
        Type::Enum(STATE.to_string())
    }

    /// Reads a type as it is written, a built-in type's or own enum's name in any case and with
    /// or without the path of the guest crate's type, `crabsim_guest::Int`. `Text`, its name
    /// before ADR 0044, is `String`. `enum_named` gives the name of the user's enum a word is, if
    /// it is one. None for anything else.
    pub fn read(text: &str, enum_named: &dyn Fn(&str) -> Option<String>) -> Option<Type> {
        let text = text.trim();
        let (name, inner) = match text.split_once('<') {
            Some((name, rest)) => (name, Some(rest.strip_suffix('>')?.trim())),
            None => (text, None),
        };
        let name = name.rsplit("::").next().unwrap_or(name).trim();
        let lower = name.to_ascii_lowercase();
        if let Some(inner) = inner {
            return match lower.as_str() {
                "list" => Type::read(inner, enum_named).map(|of| Type::List(Box::new(of))),
                _ if inner.is_empty() => None,
                "object" => Some(Type::Object(Some(inner.to_string()))),
                "class" => Some(Type::Class(Some(inner.to_string()))),
                _ => None,
            };
        }
        Some(match lower.as_str() {
            "int" => Type::Int,
            "float" => Type::Float,
            "bool" => Type::Bool,
            "string" | "text" => Type::String,
            "time" => Type::Time,
            "length" => Type::Length,
            "speed" => Type::Speed,
            "share" => Type::Share,
            "angle" => Type::Angle,
            "object" => Type::Object(None),
            "class" => Type::Class(None),
            "function" => Type::Function,
            "table" => Type::Table,
            _ => match OWN_ENUMS.into_iter().find(|own| own.eq_ignore_ascii_case(name)) {
                Some(own) => Type::Enum(own.to_string()),
                None => Type::Enum(enum_named(name)?),
            },
        })
    }
}

impl std::fmt::Display for Type {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Type::Int => "Int",
            Type::Float => "Float",
            Type::Bool => "Bool",
            Type::String => "String",
            Type::Enum(name) => name,
            Type::Time => "Time",
            Type::Length => "Length",
            Type::Speed => "Speed",
            Type::Share => "Share",
            Type::Angle => "Angle",
            Type::Object(None) => "Object",
            Type::Object(Some(class)) => return write!(f, "Object<{class}>"),
            Type::Class(None) => "Class",
            Type::Class(Some(class)) => return write!(f, "Class<{class}>"),
            Type::Function => "Function",
            Type::List(of) => return write!(f, "List<{of}>"),
            Type::Table => "Table",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Option<Type> {
        Type::read(text, &|name| (name == "Colour").then(|| name.to_string()))
    }

    #[test]
    fn a_type_is_read_back_as_it_is_written() {
        let single = [
            Type::Int, Type::Float, Type::Bool, Type::String, Type::Time, Type::Length, Type::Speed, Type::Share, Type::Angle, Type::Function, Type::Table,
            Type::state(), Type::Enum("Colour".into()), Type::Object(None), Type::Object(Some("Welding/Cell".into())), Type::Class(None), Type::Class(Some("MU".into())),
        ];
        for ty in single {
            assert_eq!(read(&ty.to_string()), Some(ty.clone()), "{ty}");
            let list = Type::List(Box::new(Type::List(Box::new(ty))));
            assert_eq!(read(&list.to_string()), Some(list.clone()), "{list}");
        }
        assert_eq!(Type::List(Box::new(Type::Object(Some("Station".into())))).to_string(), "List<Object<Station>>");
    }

    #[test]
    fn a_name_is_read_in_any_case_with_its_path_and_text_as_string() {
        assert_eq!(read("int"), Some(Type::Int));
        assert_eq!(read(" crabsim_guest::Bool "), Some(Type::Bool));
        assert_eq!(read("text"), Some(Type::String));
        assert_eq!(read("Text"), Some(Type::String));
        assert_eq!(read("state"), Some(Type::state()), "crabsim's own enum by its own name");
        assert_eq!(read("object< Station >"), Some(Type::Object(Some("Station".into()))));
    }

    #[test]
    fn anything_else_is_no_type() {
        for text in ["", "Color", "Int<Float>", "List", "List<>", "List<Color>", "Object<>", "Object<Station", "Bool>"] {
            assert_eq!(read(text), None, "{text}");
        }
    }
}
