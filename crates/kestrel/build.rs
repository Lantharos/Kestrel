use std::path::PathBuf;
use std::{env, fs};

use naga::back::spv;
use naga::valid::{Capabilities, ValidationFlags, Validator};

const SHADERS: [&str; 3] = ["surface", "blur", "shadow"];
const SHAPE: &str = "src/shaders/shape.wgsl";

fn main() {
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("cargo sets OUT_DIR"));
    println!("cargo::rerun-if-changed={SHAPE}");
    let shape = fs::read_to_string(SHAPE).expect("shader source is readable");
    for name in SHADERS {
        let path = format!("src/shaders/{name}.wgsl");
        println!("cargo::rerun-if-changed={path}");
        let source = shape.clone() + &fs::read_to_string(&path).expect("shader source is readable");
        let module = naga::front::wgsl::parse_str(&source)
            .unwrap_or_else(|error| panic!("{}", error.emit_to_string_with_path(&source, &path)));
        let info = Validator::new(ValidationFlags::all(), Capabilities::IMMEDIATES)
            .validate(&module)
            .unwrap_or_else(|error| panic!("{path}: {error:?}"));
        let mut options = spv::Options::default();
        options
            .flags
            .remove(spv::WriterFlags::ADJUST_COORDINATE_SPACE);
        let words = spv::write_vec(&module, &info, &options, None)
            .unwrap_or_else(|error| panic!("{path}: {error}"));
        let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
        fs::write(out.join(format!("{name}.spv")), bytes).expect("OUT_DIR is writable");
    }
}
