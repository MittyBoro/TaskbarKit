use std::collections::HashMap;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Devices::{DeviceAndDriverInstallation::*, Properties::*};
use windows_sys::Win32::Foundation::DEVPROPKEY;
use windows_sys::core::GUID;

const BLUETOOTH_BATTERY: DEVPROPKEY = DEVPROPKEY {
    fmtid: GUID::from_u128(0x104ea319_6ee2_4701_bd47_8ddbf425bbe5),
    pid: 2,
};

#[derive(Default)]
pub struct Batteries {
    pub containers: HashMap<u128, u8>,
    pub addresses: HashMap<String, u8>,
}

fn property<const N: usize>(
    set: HDEVINFO,
    node: &SP_DEVINFO_DATA,
    key: &DEVPROPKEY,
    kind: u32,
) -> Option<[u8; N]> {
    let mut bytes = [0; N];
    let (mut actual, mut size) = (0, 0);
    let ok = unsafe {
        SetupDiGetDevicePropertyW(
            set,
            node,
            key,
            &mut actual,
            bytes.as_mut_ptr(),
            N as u32,
            &mut size,
            0,
        )
    };
    (ok != 0 && actual == kind && size as usize == N).then_some(bytes)
}

// Classic headsets often publish their charge on a hands-free profile child.
fn ancestor_address(mut node: u32) -> Option<String> {
    loop {
        let mut buf = [0u16; 256];
        if unsafe { CM_Get_Device_IDW(node, buf.as_mut_ptr(), buf.len() as u32, 0) } != CR_SUCCESS {
            return None;
        }
        let id = String::from_utf16_lossy(&buf[..buf.iter().position(|&v| v == 0)?])
            .to_ascii_uppercase();
        if let Some(tail) = id
            .strip_prefix("BTHENUM\\DEV_")
            .or_else(|| id.strip_prefix("BTHLE\\DEV_"))
        {
            let addr = tail.split('\\').next()?;
            if addr.len() == 12 && addr.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Some(addr.into());
            }
        }
        let mut parent = 0;
        if unsafe { CM_Get_Parent(&mut parent, node, 0) } != CR_SUCCESS {
            return None;
        }
        node = parent;
    }
}

pub fn batteries() -> Batteries {
    let mut result = Batteries::default();
    let set = unsafe {
        SetupDiGetClassDevsW(null(), null(), null_mut(), DIGCF_ALLCLASSES | DIGCF_PRESENT)
    };
    if set == -1 {
        return result;
    }
    let mut node = SP_DEVINFO_DATA {
        cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
        ..Default::default()
    };
    for index in 0.. {
        if unsafe { SetupDiEnumDeviceInfo(set, index, &mut node) } == 0 {
            break;
        }
        let Some([level @ 0..=100]) = property(set, &node, &BLUETOOTH_BATTERY, DEVPROP_TYPE_BYTE)
        else {
            continue;
        };
        if let Some(raw) =
            property::<16>(set, &node, &DEVPKEY_Device_ContainerId, DEVPROP_TYPE_GUID)
        {
            let guid =
                unsafe { std::ptr::read_unaligned(raw.as_ptr().cast::<windows::core::GUID>()) };
            result.containers.insert(guid.to_u128(), level);
        }
        if let Some(addr) = ancestor_address(node.DevInst) {
            result.addresses.insert(addr, level);
        }
    }
    unsafe { SetupDiDestroyDeviceInfoList(set) };
    result
}
