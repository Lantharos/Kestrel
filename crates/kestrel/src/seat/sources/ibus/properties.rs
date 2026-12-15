use kestrel_protocols::input_sources::server::kestrel_input_sources_v1::Kind;
use zbus::Variant;

const KEY: usize = 2;
const KIND: usize = 3;
const LABEL: usize = 4;
const SENSITIVE: usize = 7;
const VISIBLE: usize = 8;
const STATE: usize = 9;
const CHILDREN: usize = 10;
const SYMBOL: usize = 11;
const LIST: usize = 2;
const TEXT: usize = 2;
const CHECKED: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Property {
    pub(crate) key: String,
    pub(crate) kind: Kind,
    pub(crate) label: String,
    pub(crate) symbol: String,
    pub(crate) sensitive: bool,
    pub(crate) visible: bool,
    pub(crate) checked: bool,
    pub(crate) children: Vec<Property>,
}

pub(super) fn list(value: &Variant) -> Vec<Property> {
    let Some(Variant::Array(items)) = fields(value).and_then(|fields| fields.get(LIST)) else {
        return Vec::new();
    };
    items.inner().iter().filter_map(property).collect()
}

pub(super) fn property(value: &Variant) -> Option<Property> {
    let fields = fields(value)?;
    let flag = |index: usize| matches!(fields.get(index), Some(Variant::Bool(true)));
    let number = |index: usize| match fields.get(index) {
        Some(Variant::U32(number)) => Some(*number),
        _ => None,
    };
    let text = |index: usize| fields.get(index).map(text).unwrap_or_default();
    Some(Property {
        key: string(fields.get(KEY)?)?,
        kind: Kind::try_from(number(KIND)?).ok()?,
        label: text(LABEL),
        symbol: text(SYMBOL),
        sensitive: flag(SENSITIVE),
        visible: flag(VISIBLE),
        checked: number(STATE) == Some(CHECKED),
        children: fields.get(CHILDREN).map(list).unwrap_or_default(),
    })
}

pub(super) fn replace(properties: &mut [Property], updated: &Property) -> bool {
    properties.iter_mut().any(|property| {
        if property.key == updated.key && property.kind == updated.kind {
            *property = Property {
                children: std::mem::take(&mut property.children),
                ..updated.clone()
            };
            return true;
        }
        replace(&mut property.children, updated)
    })
}

fn fields<'a>(value: &'a Variant<'a>) -> Option<&'a [Variant<'a>]> {
    match value {
        Variant::Variant(inner) => fields(inner),
        Variant::Structure(structure) => Some(structure.fields()),
        _ => None,
    }
}

fn text(value: &Variant) -> String {
    fields(value)
        .and_then(|fields| fields.get(TEXT))
        .and_then(string)
        .unwrap_or_default()
}

fn string(value: &Variant) -> Option<String> {
    match value {
        Variant::Str(text) => Some(text.to_string()),
        _ => None,
    }
}
