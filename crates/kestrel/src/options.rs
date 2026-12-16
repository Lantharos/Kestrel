use crate::Error;
use crate::backend::Choice;

const PEEK_HOST: &str = "roof-peek";

pub(crate) struct Options {
    pub(crate) choice: Choice,
    pub(crate) socket: Option<String>,
    pub(crate) command: Vec<String>,
}

impl Options {
    pub(crate) fn parse(mut arguments: impl Iterator<Item = String>) -> Result<Self, Error> {
        let mut options = Self {
            choice: Choice::Automatic,
            socket: None,
            command: Vec::new(),
        };
        let mut headless = false;
        let mut peek = false;
        let mut size = None;
        while let Some(argument) = arguments.next() {
            match argument.as_str() {
                "--native" => options.choice = Choice::Native,
                "--nested" => options.choice = Choice::Nested,
                "--headless" => headless = true,
                "--peek" => peek = true,
                "--virtual-monitor" => {
                    size = Some(parse_size(
                        &arguments.next().ok_or("--virtual-monitor needs a size")?,
                    )?)
                }
                "--wayland-display" => {
                    options.socket = Some(arguments.next().ok_or("--wayland-display needs a name")?)
                }
                "--" => {
                    options.command.extend(arguments.by_ref());
                }
                _ => {
                    options.command.push(argument);
                    options.command.extend(arguments.by_ref());
                }
            }
        }
        if headless {
            options.choice = Choice::Headless(size.ok_or("--headless needs --virtual-monitor")?);
        }
        if peek {
            if !options.command.is_empty() {
                return Err("--peek starts its own program".into());
            }
            options.command.push(PEEK_HOST.into());
        }
        Ok(options)
    }
}

fn parse_size(text: &str) -> Result<(u32, u32), Error> {
    let (width, height) = text.split_once('x').ok_or("sizes look like 1280x800")?;
    Ok((width.parse()?, height.parse()?))
}
