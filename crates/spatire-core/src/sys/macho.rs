//! Lookup of non-exported (file-static) symbols in a loaded image by walking its LC_SYMTAB, which
//! `dlsym` cannot see. Used for SkyLight's bridged window-management entry point.

use std::ffi::{CStr, c_char, c_void};

#[repr(C)]
struct MachHeader64 {
    magic: u32,
    cputype: i32,
    cpusubtype: i32,
    filetype: u32,
    ncmds: u32,
    sizeofcmds: u32,
    flags: u32,
    reserved: u32,
}

#[repr(C)]
struct LoadCommand {
    cmd: u32,
    cmdsize: u32,
}

#[repr(C)]
struct SegmentCommand64 {
    cmd: u32,
    cmdsize: u32,
    segname: [u8; 16],
    vmaddr: u64,
    vmsize: u64,
    fileoff: u64,
    filesize: u64,
    maxprot: i32,
    initprot: i32,
    nsects: u32,
    flags: u32,
}

#[repr(C)]
struct SymtabCommand {
    cmd: u32,
    cmdsize: u32,
    symoff: u32,
    nsyms: u32,
    stroff: u32,
    strsize: u32,
}

#[repr(C)]
struct Nlist64 {
    n_strx: u32,
    n_type: u8,
    n_sect: u8,
    n_desc: u16,
    n_value: u64,
}

const LC_SEGMENT_64: u32 = 0x19;
const LC_SYMTAB: u32 = 0x2;
const N_STAB: u8 = 0xe0;

unsafe extern "C" {
    fn _dyld_image_count() -> u32;
    fn _dyld_get_image_name(index: u32) -> *const c_char;
    fn _dyld_get_image_header(index: u32) -> *const c_void;
    fn _dyld_get_image_vmaddr_slide(index: u32) -> isize;
}

/// Symbols in the image whose path ends with `image_suffix` and whose name contains `needle`,
/// with their run-time addresses.
pub fn find_symbols(image_suffix: &str, needle: &str) -> Vec<(String, usize)> {
    let mut found = Vec::new();
    let count = unsafe { _dyld_image_count() };
    for index in 0..count {
        let name = unsafe { CStr::from_ptr(_dyld_get_image_name(index)) };
        if !name.to_string_lossy().ends_with(image_suffix) {
            continue;
        }
        let header = unsafe { _dyld_get_image_header(index) } as *const MachHeader64;
        let slide = unsafe { _dyld_get_image_vmaddr_slide(index) };
        unsafe { scan_image(header, slide, needle, &mut found) };
    }
    found
}

unsafe fn scan_image(
    header: *const MachHeader64,
    slide: isize,
    needle: &str,
    found: &mut Vec<(String, usize)>,
) {
    let mut linkedit: Option<&SegmentCommand64> = None;
    let mut symtab: Option<&SymtabCommand> = None;
    let mut cursor = unsafe { header.add(1) } as *const u8;
    for _ in 0..unsafe { (*header).ncmds } {
        let lc = unsafe { &*(cursor as *const LoadCommand) };
        match lc.cmd {
            LC_SEGMENT_64 => {
                let seg = unsafe { &*(cursor as *const SegmentCommand64) };
                if seg.segname.starts_with(b"__LINKEDIT\0") {
                    linkedit = Some(seg);
                }
            }
            LC_SYMTAB => symtab = Some(unsafe { &*(cursor as *const SymtabCommand) }),
            _ => {}
        }
        cursor = unsafe { cursor.add(lc.cmdsize as usize) };
    }
    let (Some(linkedit), Some(symtab)) = (linkedit, symtab) else {
        return;
    };
    let base = (linkedit.vmaddr as isize + slide - linkedit.fileoff as isize) as usize;
    let symbols = (base + symtab.symoff as usize) as *const Nlist64;
    let strings = (base + symtab.stroff as usize) as *const c_char;
    for i in 0..symtab.nsyms as usize {
        let sym = unsafe { &*symbols.add(i) };
        if sym.n_type & N_STAB != 0 || sym.n_value == 0 || sym.n_strx >= symtab.strsize {
            continue;
        }
        let name = unsafe { CStr::from_ptr(strings.add(sym.n_strx as usize)) }.to_string_lossy();
        if name.contains(needle) {
            found.push((name.into_owned(), (sym.n_value as isize + slide) as usize));
        }
    }
}
