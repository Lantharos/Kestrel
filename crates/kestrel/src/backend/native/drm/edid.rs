use crate::color::ColordDevice;

const HEADER: [u8; 8] = [0, 255, 255, 255, 255, 255, 255, 0];
const DESCRIPTORS: [usize; 4] = [54, 72, 90, 108];
const MONITOR_NAME: u8 = 0xfc;
const SERIAL_NUMBER: u8 = 0xff;
const EMBEDDED: [&str; 3] = ["eDP", "LVDS", "DSI"];

pub(crate) struct Identity {
    pub(crate) make: String,
    pub(crate) model: String,
    pub(crate) serial: String,
    pub(crate) colord_model: String,
    pub(crate) colord_serial: String,
}

pub(crate) fn identify(edid: &[u8]) -> Option<Identity> {
    if edid.len() < 128 || edid[..8] != HEADER {
        return None;
    }
    let code = u16::from_be_bytes([edid[8], edid[9]]);
    let make: String = [10, 5, 0]
        .iter()
        .map(|shift| char::from(b'@' + ((code >> shift) & 0x1f) as u8))
        .collect();
    let text = |kind: u8| {
        DESCRIPTORS
            .iter()
            .map(|&at| &edid[at..at + 18])
            .find(|descriptor| descriptor[..3] == [0, 0, 0] && descriptor[3] == kind)
            .map(|descriptor| {
                String::from_utf8_lossy(&descriptor[5..])
                    .trim_end_matches(['\n', ' ', '\0'])
                    .to_owned()
            })
    };
    let product = u16::from_le_bytes([edid[10], edid[11]]);
    let name = text(MONITOR_NAME);
    let number = u32::from_le_bytes([edid[12], edid[13], edid[14], edid[15]]);
    let written_serial = text(SERIAL_NUMBER);
    let written = |text: &Option<String>| text.clone().filter(|text| !text.is_empty());
    Some(Identity {
        make,
        colord_model: written(&name).unwrap_or_else(|| format!("0x{product:04x}")),
        colord_serial: written(&written_serial).unwrap_or_else(|| format!("0x{number:08x}")),
        model: name.unwrap_or_else(|| format!("{product:04X}")),
        serial: written_serial
            .or_else(|| (number != 0).then(|| number.to_string()))
            .unwrap_or_default(),
    })
}

pub(crate) fn colord_device(identity: Option<&Identity>, connector: &str) -> ColordDevice {
    let embedded = EMBEDDED.iter().any(|kind| connector.starts_with(kind));
    let Some(identity) = identity else {
        return ColordDevice {
            id: format!("xrandr-{connector}"),
            vendor: String::new(),
            model: String::new(),
            serial: String::new(),
            connector: connector.to_owned(),
            embedded,
        };
    };
    let vendor = udev::Hwdb::new()
        .ok()
        .and_then(|hwdb| {
            let modalias = format!("acpi:{}:", identity.make);
            Some(
                hwdb.query_one(modalias.as_str(), "ID_VENDOR_FROM_DATABASE")?
                    .to_string_lossy()
                    .into_owned(),
            )
        })
        .unwrap_or_else(|| identity.make.clone());
    ColordDevice {
        id: format!(
            "xrandr-{vendor}-{}-{}",
            identity.colord_model, identity.colord_serial
        ),
        vendor,
        model: identity.colord_model.clone(),
        serial: identity.colord_serial.clone(),
        connector: connector.to_owned(),
        embedded,
    }
}
