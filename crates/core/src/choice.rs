//! Writes a list of choices once: the saved name, the name on screen and a line of help.
//! The saved name is the variant, so renaming one changes the project format.

macro_rules! choice {
    ($(#[$meta:meta])* $Name:ident {
        $($(#[$variant:meta])* $Variant:ident = $name:literal, $help:literal;)+
    }) => {
        #[derive(
            Debug, Clone, Copy, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize,
        )]
        $(#[$meta])*
        pub enum $Name {
            $(#[doc = $help] $(#[$variant])* $Variant,)+
        }

        impl $Name {
            /// Every choice, in the order of the menus.
            pub const ALL: [Self; [$($name),+].len()] = [$(Self::$Variant),+];

            /// The name on screen.
            #[must_use]
            pub const fn name(self) -> &'static str {
                match self {
                    $(Self::$Variant => $name,)+
                }
            }

            /// One line of help.
            #[must_use]
            pub const fn description(self) -> &'static str {
                match self {
                    $(Self::$Variant => $help,)+
                }
            }
        }
    };
}

pub(crate) use choice;
