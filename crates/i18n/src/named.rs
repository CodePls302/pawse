use crate::SharedString;

/// Declares a table and, beside its fields, `get`: the same strings by field name.
macro_rules! named {
    (
        $(#[$meta:meta])*
        pub struct $name:ident {
            $($(#[$field_meta:meta])* $vis:vis $field:ident : $kind:ty),* $(,)?
        }
    ) => {
        $(#[$meta])*
        pub struct $name {
            $($(#[$field_meta])* $vis $field: $kind),*
        }

        impl $name {
            /// The text of the field called `key`.
            pub fn get(&self, key: &str) -> Option<&str> {
                use $crate::named::Text;
                match key {
                    $(stringify!($field) => self.$field.text(),)*
                    _ => None,
                }
            }
        }
    };
}

pub(crate) trait Text {
    fn text(&self) -> Option<&str>;
}

impl Text for SharedString {
    fn text(&self) -> Option<&str> {
        Some(self.as_str())
    }
}

impl Text for crate::Plural {
    fn text(&self) -> Option<&str> {
        None
    }
}
