//! The notation the presentation tables are written in.
macro_rules! modules {
    (@graph $default:ident $override:ident) => { modules!(@graph $override) };
    (@graph Grid) => { None };
    (@graph $graph:ident) => { Some(crate::authoring::operations::InstrumentGraph::$graph) };
    ($default:ident; $($(@$placement:ident)? $variant:literal $category:ident $name:literal / $short:literal $description:literal
        [$($tag:literal),*] {
            $($tier:ident $title:literal {
                $($key:literal $label:literal / $caption:literal $help:literal;)*
            })*
        }
    )*) => {
        &[$(crate::authoring::presentation::ModulePresentation {
            variant: $variant,
            instrument_graph: modules!(@graph $default $($placement)?),
            name: $name,
            short_name: $short,
            description: $description,
            category: crate::authoring::presentation::Category::$category,
            tags: &[$($tag),*],
            groups: &[$(crate::authoring::presentation::Group {
                title: $title,
                tier: crate::authoring::presentation::Tier::$tier,
                fields: &[$(crate::authoring::presentation::FieldText {
                    key: $key,
                    label: $label,
                    caption: $caption,
                    description: $help,
                }),*],
            }),*],
        }),*]
    };
}
pub(super) use modules;
