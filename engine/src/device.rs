//! Windows output devices.

use wasapi::{Device, DeviceEnumerator, Direction};

pub type Res<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

pub fn render_devices() -> Res<Vec<Device>> {
    let collection = DeviceEnumerator::new()?.get_device_collection(Direction::Render)?;
    let mut devices = Vec::new();
    for index in 0..collection.get_nbr_devices()? {
        devices.push(collection.get_device_at_index(index)?);
    }
    Ok(devices)
}

pub fn default_render_id() -> Res<String> {
    Ok(DeviceEnumerator::new()?.get_default_device(Direction::Render)?.get_id()?)
}
