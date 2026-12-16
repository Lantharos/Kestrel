use std::io::Cursor;
use std::mem::size_of;
use std::time::Duration;

use pipewire::spa::buffer::DataType;
use pipewire::spa::param::ParamType;
use pipewire::spa::param::format::{FormatProperties, MediaSubtype, MediaType};
use pipewire::spa::param::video::VideoFormat;
use pipewire::spa::pod::deserialize::PodDeserializer;
use pipewire::spa::pod::serialize::PodSerializer;
use pipewire::spa::pod::{ChoiceValue, Object, Pod, Property, PropertyFlags, Value, property};
use pipewire::spa::sys;
use pipewire::spa::utils::{Choice, ChoiceEnum, ChoiceFlags, Fraction, Rectangle, SpaTypes};

use crate::wayland::capture::Constraints;

const MAX_FRAMERATE: Fraction = Fraction { num: 60, denom: 1 };
const MIN_FRAMERATE: Fraction = Fraction { num: 1, denom: 1 };
const BUFFERS: i32 = 4;
pub(crate) const CURSOR_LIMIT: u32 = 384;

#[derive(Clone, PartialEq)]
pub(crate) enum Memory {
    Shm,
    Dmabuf(u64),
}

pub(crate) enum Chosen {
    Memory(Memory),
    Unfixed(Vec<u64>),
}

pub(crate) fn formats(constraints: &Constraints, modifiers: Option<&[u64]>) -> Vec<Vec<u8>> {
    let dmabuf = modifiers
        .filter(|modifiers| !modifiers.is_empty())
        .map(|modifiers| {
            let choices = Value::Choice(ChoiceValue::Long(Choice(
                ChoiceFlags::empty(),
                ChoiceEnum::Enum {
                    default: modifiers[0] as i64,
                    alternatives: modifiers.iter().map(|&modifier| modifier as i64).collect(),
                },
            )));
            format(
                constraints,
                Some(Property {
                    key: sys::SPA_FORMAT_VIDEO_modifier,
                    flags: PropertyFlags::MANDATORY | PropertyFlags::DONT_FIXATE,
                    value: choices,
                }),
            )
        });
    dmabuf
        .into_iter()
        .chain(std::iter::once(format(constraints, None)))
        .collect()
}

pub(crate) fn fixed_formats(constraints: &Constraints, modifier: u64) -> Vec<Vec<u8>> {
    let fixed = Property {
        key: sys::SPA_FORMAT_VIDEO_modifier,
        flags: PropertyFlags::MANDATORY,
        value: Value::Long(modifier as i64),
    };
    vec![format(constraints, Some(fixed)), format(constraints, None)]
}

pub(crate) fn chosen(format: &Pod) -> Option<Chosen> {
    let (_, Value::Object(object)) =
        PodDeserializer::deserialize_any_from(format.as_bytes()).ok()?
    else {
        return None;
    };
    let Some(modifier) = object
        .properties
        .iter()
        .find(|property| property.key == sys::SPA_FORMAT_VIDEO_modifier)
    else {
        return Some(Chosen::Memory(Memory::Shm));
    };
    let fixed = !modifier.flags.contains(PropertyFlags::DONT_FIXATE);
    match &modifier.value {
        Value::Long(modifier) => Some(Chosen::Memory(Memory::Dmabuf(*modifier as u64))),
        Value::Choice(ChoiceValue::Long(Choice(_, choices))) => {
            let modifiers: Vec<u64> = match choices {
                ChoiceEnum::None(only) => vec![*only as u64],
                ChoiceEnum::Enum { alternatives, .. } => alternatives
                    .iter()
                    .map(|&modifier| modifier as u64)
                    .collect(),
                _ => return None,
            };
            match modifiers.as_slice() {
                [only] if fixed => Some(Chosen::Memory(Memory::Dmabuf(*only))),
                _ => Some(Chosen::Unfixed(modifiers)),
            }
        }
        _ => None,
    }
}

pub(crate) fn frame_interval(format: &Pod) -> Duration {
    let Ok((_, Value::Object(object))) = PodDeserializer::deserialize_any_from(format.as_bytes())
    else {
        return Duration::ZERO;
    };
    object
        .properties
        .iter()
        .find(|property| property.key == FormatProperties::VideoMaxFramerate.as_raw())
        .and_then(|property| match property.value {
            Value::Fraction(rate) => Some(rate),
            Value::Choice(ChoiceValue::Fraction(Choice(_, ChoiceEnum::Range { default, .. }))) => {
                Some(default)
            }
            _ => None,
        })
        .filter(|rate| rate.num > 0)
        .map_or(Duration::ZERO, |rate| {
            Duration::from_secs_f64(f64::from(rate.denom) / f64::from(rate.num))
        })
}

pub(crate) fn buffers(constraints: &Constraints, memory: &Memory) -> Vec<u8> {
    let data_type = match memory {
        Memory::Shm => DataType::MemFd,
        Memory::Dmabuf(_) => DataType::DmaBuf,
    };
    serialize(Object {
        type_: SpaTypes::ObjectParamBuffers.as_raw(),
        id: ParamType::Buffers.as_raw(),
        properties: vec![
            Property::new(sys::SPA_PARAM_BUFFERS_buffers, Value::Int(BUFFERS)),
            Property::new(sys::SPA_PARAM_BUFFERS_blocks, Value::Int(1)),
            Property::new(
                sys::SPA_PARAM_BUFFERS_size,
                Value::Int(constraints.len() as i32),
            ),
            Property::new(
                sys::SPA_PARAM_BUFFERS_stride,
                Value::Int(constraints.stride() as i32),
            ),
            Property::new(
                sys::SPA_PARAM_BUFFERS_dataType,
                Value::Int(1 << data_type.as_raw()),
            ),
        ],
    })
}

pub(crate) fn cursor_meta() -> Vec<u8> {
    serialize(Object {
        type_: SpaTypes::ObjectParamMeta.as_raw(),
        id: ParamType::Meta.as_raw(),
        properties: vec![
            Property::new(
                sys::SPA_PARAM_META_type,
                Value::Id(pipewire::spa::utils::Id(sys::SPA_META_Cursor)),
            ),
            Property::new(
                sys::SPA_PARAM_META_size,
                Value::Int(cursor_meta_size() as i32),
            ),
        ],
    })
}

pub(crate) fn cursor_meta_size() -> usize {
    size_of::<sys::spa_meta_cursor>()
        + size_of::<sys::spa_meta_bitmap>()
        + (CURSOR_LIMIT * CURSOR_LIMIT * 4) as usize
}

fn format(constraints: &Constraints, modifier: Option<Property>) -> Vec<u8> {
    let video_format = if constraints.alpha {
        VideoFormat::BGRA
    } else {
        VideoFormat::BGRx
    };
    let mut properties = vec![
        property!(FormatProperties::MediaType, Id, MediaType::Video),
        property!(FormatProperties::MediaSubtype, Id, MediaSubtype::Raw),
        property!(FormatProperties::VideoFormat, Id, video_format),
        property!(
            FormatProperties::VideoSize,
            Rectangle,
            Rectangle {
                width: constraints.size.0,
                height: constraints.size.1,
            }
        ),
        property!(
            FormatProperties::VideoFramerate,
            Fraction,
            Fraction { num: 0, denom: 1 }
        ),
        Property::new(
            FormatProperties::VideoMaxFramerate.as_raw(),
            Value::Choice(ChoiceValue::Fraction(Choice(
                ChoiceFlags::empty(),
                ChoiceEnum::Range {
                    default: MAX_FRAMERATE,
                    min: MIN_FRAMERATE,
                    max: MAX_FRAMERATE,
                },
            ))),
        ),
    ];
    properties.extend(modifier);
    serialize(Object {
        type_: SpaTypes::ObjectParamFormat.as_raw(),
        id: ParamType::EnumFormat.as_raw(),
        properties,
    })
}

fn serialize(object: Object) -> Vec<u8> {
    PodSerializer::serialize(Cursor::new(Vec::new()), &Value::Object(object))
        .expect("format pods serialize")
        .0
        .into_inner()
}
