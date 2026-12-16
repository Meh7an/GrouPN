//! The names NetworkManager shows for this device's adapters, read over the system bus with
//! gio: each device's interface name and the name of the connection active on it ("Wired
//! connection 1", a Wi-Fi network's name). Without NetworkManager there are none, and the app
//! names adapters by their kind or kernel name.

use std::collections::HashMap;

use gtk::{gio, glib, prelude::*};

const SERVICE: &str = "org.freedesktop.NetworkManager";
const PATH: &str = "/org/freedesktop/NetworkManager";
const DEVICE: &str = "org.freedesktop.NetworkManager.Device";
const ACTIVE: &str = "org.freedesktop.NetworkManager.Connection.Active";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const TIMEOUT_MS: i32 = 2000;

/// Kernel name to NetworkManager's connection name, for the devices with an active connection.
pub async fn read() -> HashMap<String, String> {
    let Ok(bus) = gio::bus_get_future(gio::BusType::System).await else {
        return HashMap::new();
    };
    let Some(devices) = call(&bus, PATH, SERVICE, "GetDevices", None).await else {
        return HashMap::new();
    };
    let mut names = HashMap::new();
    for index in 0..devices.child_value(0).n_children() {
        let device = devices.child_value(0).child_value(index);
        let Some(device) = device.str() else {
            continue;
        };
        let interface = property(&bus, device, DEVICE, "Interface").await;
        let active = property(&bus, device, DEVICE, "ActiveConnection").await;
        let (Some(interface), Some(active)) = (interface, active) else {
            continue;
        };
        if active == "/" {
            continue;
        }
        if let Some(name) = property(&bus, &active, ACTIVE, "Id").await {
            names.insert(interface, name);
        }
    }
    names
}

/// A string or object path property of the object at `path`.
async fn property(
    bus: &gio::DBusConnection,
    path: &str,
    interface: &str,
    name: &str,
) -> Option<String> {
    let args = (interface, name).to_variant();
    let answer = call(bus, path, PROPERTIES, "Get", Some(&args)).await?;
    let value = answer.child_value(0).as_variant()?;
    value.str().map(str::to_owned)
}

async fn call(
    bus: &gio::DBusConnection,
    path: &str,
    interface: &str,
    method: &str,
    args: Option<&glib::Variant>,
) -> Option<glib::Variant> {
    bus.call_future(
        Some(SERVICE),
        path,
        interface,
        method,
        args,
        None,
        gio::DBusCallFlags::NONE,
        TIMEOUT_MS,
    )
    .await
    .ok()
}
