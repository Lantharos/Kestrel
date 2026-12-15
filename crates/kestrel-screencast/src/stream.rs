use std::cell::{Cell, RefCell};
use std::io::Cursor;
use std::os::fd::OwnedFd;
use std::rc::Rc;

use pipewire::main_loop::MainLoopRc;
use pipewire::spa::buffer::DataType;
use pipewire::spa::param::ParamType;
use pipewire::spa::param::format::{FormatProperties, MediaSubtype, MediaType};
use pipewire::spa::param::video::VideoFormat;
use pipewire::spa::pod::serialize::PodSerializer;
use pipewire::spa::pod::{Object, Pod, Property, Value, property};
use pipewire::spa::support::system::IoFlags;
use pipewire::spa::sys;
use pipewire::spa::utils::{Direction, Fraction, Rectangle, SpaTypes};
use pipewire::stream::{Stream, StreamFlags, StreamRc, StreamState};
use pipewire::{context::ContextRc, keys, properties::properties};

use crate::Error;
use crate::capture::{Capture, Frame, Layout};
use crate::source::Subject;

const MAX_FRAMERATE: Fraction = Fraction { num: 60, denom: 1 };
const BUFFERS: i32 = 4;

pub(crate) fn run(subject: &Subject) -> Result<(), Error> {
    let capture = Capture::new(subject)?;
    let layout = capture.layout();
    let poll: OwnedFd = capture
        .connection()
        .backend()
        .poll_fd()
        .try_clone_to_owned()?;
    pipewire::init();
    let main_loop = MainLoopRc::new(None)?;
    let context = ContextRc::new(&main_loop, None)?;
    let core = context.connect_rc(None)?;
    let stream = StreamRc::new(
        core,
        "kestrel-screencast",
        properties! {
            *keys::MEDIA_CLASS => "Video/Source",
            *keys::MEDIA_TYPE => "Video",
            *keys::MEDIA_CATEGORY => "Capture",
            *keys::MEDIA_ROLE => "Screen",
        },
    )?;
    let streamed = Rc::new(Cell::new(layout));
    let _listener = stream
        .add_local_listener::<()>()
        .state_changed(move |stream, _, _, state| {
            if state == StreamState::Paused {
                println!("{} {} {}", stream.node_id(), layout.width, layout.height);
            }
        })
        .param_changed({
            let streamed = streamed.clone();
            move |stream, _, id, format| {
                if id != ParamType::Format.as_raw() || format.is_none() {
                    return;
                }
                let buffers = buffers(streamed.get());
                let params = &mut [Pod::from_bytes(&buffers).expect("serialized pods parse")];
                if let Err(error) = stream.update_params(params) {
                    eprintln!("kestrel-screencast: {error}");
                }
            }
        })
        .register()?;
    let format = format(layout);
    stream.connect(
        Direction::Output,
        None,
        StreamFlags::DRIVER | StreamFlags::MAP_BUFFERS,
        &mut [Pod::from_bytes(&format).expect("serialized pods parse")],
    )?;

    let capture = Rc::new(RefCell::new(capture));
    capture.borrow_mut().request()?;
    let _io = main_loop.loop_().add_io(poll, IoFlags::IN, {
        let main_loop = main_loop.clone();
        let stream = stream.clone();
        move |_| {
            if let Err(error) = forward(&mut capture.borrow_mut(), &stream, &streamed) {
                eprintln!("kestrel-screencast: {error}");
                main_loop.quit();
            }
        }
    });
    main_loop.run();
    Ok(())
}

fn forward(capture: &mut Capture, stream: &Stream, streamed: &Cell<Layout>) -> Result<(), Error> {
    match capture.dispatch()? {
        Frame::Pending => return Ok(()),
        Frame::Retry => {}
        Frame::Ready(layout, bytes) if layout == streamed.get() => push(stream, layout, bytes),
        Frame::Ready(layout, _) => {
            streamed.set(layout);
            let format = format(layout);
            stream
                .update_params(&mut [Pod::from_bytes(&format).expect("serialized pods parse")])?;
        }
    }
    capture.request()
}

fn push(stream: &Stream, layout: Layout, bytes: &[u8]) {
    let Some(mut buffer) = stream.dequeue_buffer() else {
        return;
    };
    let data = &mut buffer.datas_mut()[0];
    let Some(target) = data.data() else {
        return;
    };
    let len = bytes.len().min(target.len());
    target[..len].copy_from_slice(&bytes[..len]);
    let chunk = data.chunk_mut();
    *chunk.offset_mut() = 0;
    *chunk.stride_mut() = layout.stride() as i32;
    *chunk.size_mut() = len as u32;
}

fn buffers(layout: Layout) -> Vec<u8> {
    let data_types = (1 << DataType::MemFd.as_raw()) | (1 << DataType::MemPtr.as_raw());
    serialize(Object {
        type_: SpaTypes::ObjectParamBuffers.as_raw(),
        id: ParamType::Buffers.as_raw(),
        properties: vec![
            Property::new(sys::SPA_PARAM_BUFFERS_buffers, Value::Int(BUFFERS)),
            Property::new(sys::SPA_PARAM_BUFFERS_blocks, Value::Int(1)),
            Property::new(
                sys::SPA_PARAM_BUFFERS_size,
                Value::Int((layout.stride() * layout.height) as i32),
            ),
            Property::new(
                sys::SPA_PARAM_BUFFERS_stride,
                Value::Int(layout.stride() as i32),
            ),
            Property::new(sys::SPA_PARAM_BUFFERS_dataType, Value::Int(data_types)),
        ],
    })
}

fn format(layout: Layout) -> Vec<u8> {
    serialize(Object {
        type_: SpaTypes::ObjectParamFormat.as_raw(),
        id: ParamType::EnumFormat.as_raw(),
        properties: vec![
            property!(FormatProperties::MediaType, Id, MediaType::Video),
            property!(FormatProperties::MediaSubtype, Id, MediaSubtype::Raw),
            property!(
                FormatProperties::VideoFormat,
                Id,
                if layout.alpha {
                    VideoFormat::BGRA
                } else {
                    VideoFormat::BGRx
                }
            ),
            property!(
                FormatProperties::VideoSize,
                Rectangle,
                Rectangle {
                    width: layout.width,
                    height: layout.height,
                }
            ),
            property!(
                FormatProperties::VideoFramerate,
                Fraction,
                Fraction { num: 0, denom: 1 }
            ),
            property!(FormatProperties::VideoMaxFramerate, Fraction, MAX_FRAMERATE),
        ],
    })
}

fn serialize(object: Object) -> Vec<u8> {
    PodSerializer::serialize(Cursor::new(Vec::new()), &Value::Object(object))
        .expect("format pods serialize")
        .0
        .into_inner()
}
