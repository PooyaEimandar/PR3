//! An in-place rewrite can preserve the size, creation time and last-write
//! time. Use the file reference and its last journal update together.

use std::fs::{File, Metadata};
use std::io;
use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
use std::path::Path;
use windows_sys::Win32::{
    Foundation::MAX_PATH,
    Storage::FileSystem::{FILE_SHARE_DELETE, FILE_SHARE_READ},
    System::{
        IO::DeviceIoControl,
        Ioctl::{FSCTL_READ_FILE_USN_DATA, READ_FILE_USN_DATA, USN_RECORD_V2},
    },
};

pub(super) fn metadata_and_version(path: &Path) -> io::Result<(Metadata, Option<(u64, i64)>)> {
    // Query both values on the same handle, with no concurrent writer.
    // Release it immediately so the cache never keeps a model locked.
    let file = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
        .open(path)?;
    Ok((file.metadata()?, version(&file)))
}

fn version(file: &File) -> Option<(u64, i64)> {
    // Ask only for the layout we understand. The record ends in a variable
    // length UTF-16 file name, which we do not need to interpret.
    #[repr(C)]
    struct Buffer {
        record: USN_RECORD_V2,
        name: [u16; MAX_PATH as usize],
    }
    let request = READ_FILE_USN_DATA {
        MinMajorVersion: 2,
        MaxMajorVersion: 2,
    };
    let mut output = Buffer {
        record: USN_RECORD_V2::default(),
        name: [0; MAX_PATH as usize],
    };
    let mut returned = 0;
    // SAFETY: The file owns a live synchronous handle. Both buffers and the
    // byte count are valid for the duration of this non-overlapped call.
    let ok = unsafe {
        DeviceIoControl(
            file.as_raw_handle(),
            FSCTL_READ_FILE_USN_DATA,
            (&raw const request).cast(),
            size_of::<READ_FILE_USN_DATA>() as u32,
            (&raw mut output).cast(),
            size_of::<Buffer>() as u32,
            &mut returned,
            std::ptr::null_mut(),
        )
    };
    let record = output.record;
    (ok != 0
        && record.MajorVersion == 2
        && record.RecordLength <= returned
        && record.RecordLength as usize >= std::mem::offset_of!(USN_RECORD_V2, FileName)
        && record.Usn > 0)
        .then_some((record.FileReferenceNumber, record.Usn))
}
