//! Linux: enumerate drives through sysfs and use SG_IO to probe discs and read sectors.

use super::{derive_write_speeds, mmc, OpticalDriveInfo, TimedDrive, TimedRead};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::sync::atomic::AtomicBool;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const SG_IO: libc::c_ulong = 0x2285;
const SG_DXFER_NONE: i32 = -1;
const SG_DXFER_FROM_DEV: i32 = -3;

#[repr(C)]
struct SgIoHdr {
    interface_id: i32,
    dxfer_direction: i32,
    cmd_len: u8,
    mx_sb_len: u8,
    iovec_count: u16,
    dxfer_len: u32,
    dxferp: *mut u8,
    cmdp: *const u8,
    sbp: *mut u8,
    timeout: u32,
    flags: u32,
    pack_id: i32,
    usr_ptr: *mut libc::c_void,
    status: u8,
    masked_status: u8,
    msg_status: u8,
    sb_len_wr: u8,
    host_status: u16,
    driver_status: u16,
    resid: i32,
    duration: u32,
    info: u32,
}

pub struct LinuxDrive {
    file: std::fs::File,
    epoch: Instant,
}

impl LinuxDrive {
    fn exec(&mut self, cdb: &[u8], data: Option<&mut [u8]>) -> Result<(), String> {
        self.transfer(cdb, data, 30_000).map(|_| ())
    }

    fn transfer(&mut self, cdb: &[u8], data: Option<&mut [u8]>, timeout_ms: u32) -> Result<usize, String> {
        let (dir, ptr, len) = match data {
            Some(d) => (SG_DXFER_FROM_DEV, d.as_mut_ptr(), d.len() as u32),
            None => (SG_DXFER_NONE, std::ptr::null_mut(), 0),
        };
        let mut sense = [0u8; 32];
        let mut h: SgIoHdr = unsafe { std::mem::zeroed() };
        h.interface_id = 'S' as i32;
        h.dxfer_direction = dir;
        h.cmd_len = cdb.len() as u8;
        h.mx_sb_len = sense.len() as u8;
        h.dxfer_len = len;
        h.dxferp = ptr;
        h.cmdp = cdb.as_ptr();
        h.sbp = sense.as_mut_ptr();
        h.timeout = timeout_ms;
        if unsafe { libc::ioctl(self.file.as_raw_fd(), SG_IO as _, &mut h) } != 0 {
            return Err(format!("SG_IO 失败：{}", std::io::Error::last_os_error()));
        }
        if h.status != 0 {
            let op = cdb.first().copied().unwrap_or(0);
            return Err(super::sense_failure(op, h.status, sense[2] & 15, sense[12], sense[13]));
        }
        if h.host_status != 0 || h.driver_status != 0 {
            let op = cdb.first().copied().unwrap_or(0);
            return Err(format!("{} 失败：主机 {}，驱动 {}", super::command_name(op), h.host_status, h.driver_status));
        }
        // A short READ DISC INFORMATION reply leaves zeros in the buffer that would look like a blank disc.
        Ok(len.saturating_sub(h.resid as u32) as usize)
    }

    fn query(&mut self, cdb: &[u8], len: usize) -> Vec<u8> {
        let mut b = vec![0; len];
        let n = self.transfer(cdb, Some(&mut b), 5_000).unwrap_or(0);
        b.truncate(n);
        b
    }
}

impl TimedDrive for LinuxDrive {
    fn read_timed(&mut self, lba: u32, fua: bool) -> Result<TimedRead, String> {
        let mut b = vec![0u8; 2048];
        self.exec(&mmc::read12(lba, 1, fua), Some(&mut b))?;
        Ok(TimedRead { t_end_ns: self.epoch.elapsed().as_nanos() as f64 })
    }

    fn read_sector(&mut self, lba: u32, buf: &mut [u8; 2048]) -> Result<(), String> {
        self.exec(&mmc::read12(lba, 1, false), Some(&mut buf[..]))
    }

    fn read_raw_sector(&mut self, lba: u32, buf: &mut [u8; 2352]) -> Result<(), String> {
        self.exec(&mmc::read_cd_raw(lba), Some(&mut buf[..]))
    }

    fn capacity(&mut self) -> Result<u32, String> {
        let mut b = [0u8; 8];
        self.exec(&mmc::read_capacity(), Some(&mut b))?;
        Ok(mmc::parse_capacity(&b))
    }

    fn supports_fua(&self) -> bool {
        true
    }

    fn set_read_speed(&mut self, kbps: u16) -> Result<(), String> {
        self.exec(&mmc::set_speed(kbps), None)
    }

    fn wake_cav(&mut self, target_kbps: u16, total_sectors: u32, cancel: &AtomicBool) -> Result<bool, String> {
        super::wake_cav_sequence(target_kbps, total_sectors, false, cancel, |cdb, data_out, data| {
            !data_out && self.exec(cdb, data).is_ok()
        })
    }

    fn host_wait(&mut self, ns: u64) {
        std::thread::sleep(Duration::from_nanos(ns));
    }
}

pub fn open(id: &str) -> Result<Box<dyn TimedDrive>, String> {
    let file = std::fs::File::open(id).map_err(|e| format!("打不开 {id}：{e}"))?;
    Ok(Box::new(LinuxDrive { file, epoch: Instant::now() }))
}

pub fn eject(id: &str) -> Result<(), String> {
    match std::process::Command::new("eject").arg(id).status() {
        Ok(s) if s.success() => Ok(()),
        Ok(_) => Err("光驱没有弹出，可能有别的程序正在使用这张光盘".into()),
        Err(e) => Err(format!("eject 运行不了：{e}")),
    }
}

/// Returns whether the report can be cached. After insertion the drive may report
/// the disc type before it knows the status and capacity.
fn probe(info: &mut OpticalDriveInfo, mut read: impl FnMut(&[u8], usize) -> Vec<u8>) -> bool {
    let config = read(&mmc::GET_CURRENT_PROFILE, 8);
    let Some(&[hi, lo]) = config.get(6..8) else { return false };
    let profile = u16::from_be_bytes([hi, lo]);
    if profile == 0 {
        return false;
    }
    info.media_present = true;
    let Some(kind) = mmc::profile_media_type(profile) else {
        info.media_type = format!("MMC {profile:#06x}");
        return false;
    };
    info.media_type = kind.into();
    if !super::is_supported_media(kind) {
        return false;
    }

    let disc = read(&mmc::READ_DISC_INFORMATION, 34);
    // Never treat a read-only disc or an invalid or missing status as blank.
    let status_known = disc.len() >= 3 && disc[..2] != [0, 0];
    if !status_known && super::can_rewrite(kind) {
        // An unreadable status is not permission to overwrite a disc.
        info.probing = true;
        return false;
    }
    info.is_blank = status_known && !kind.ends_with("-ROM") && mmc::disc_status(&disc) == 0;
    // A blank disc has no readable sectors yet, so prefer the free space on its open track.
    let free = mmc::last_track(&disc)
        .filter(|_| info.is_blank)
        .and_then(|track| mmc::parse_track_free_blocks(&read(&mmc::read_track_info(track, 40), 40)).filter(|&n| n > 0));
    info.total_sectors = free.unwrap_or_else(|| {
        let capacity = read(&mmc::read_capacity(), 8);
        let Ok(b) = <&[u8; 8]>::try_from(capacity.as_slice()) else { return 0 };
        // 0xffffffff calls for READ CAPACITY(16); it is not the last sector address.
        if b[..4] == [0xff; 4] || b[..4] == [0; 4] {
            0
        } else {
            mmc::parse_capacity(b)
        }
    });

    if kind.starts_with("DVD") {
        let structure = read(&mmc::read_disc_structure(0, 4096), 4096);
        let mid = if kind.starts_with("DVD+") { mmc::parse_adip_id(&structure) } else { mmc::parse_medium_id(&structure) };
        info.media_id = mid.unwrap_or_default();
    }
    if info.is_blank || super::can_rewrite(kind) {
        let performance = read(&mmc::get_performance_write_speeds(16), 8 + 16 * 16);
        let kbps = if kind.starts_with("CD") { 176.4 } else { 1385.0 };
        let mut speeds: Vec<u8> = mmc::parse_write_speed_descriptors(&performance)
            .iter()
            .map(|d| (d.write_kbps as f64 / kbps).round() as u8)
            .filter(|x| (1..=52).contains(x))
            .collect();
        speeds.sort_unstable();
        speeds.dedup();
        (info.write_speeds, info.max_write_speed) = derive_write_speeds(kind, info.is_blank, speeds, None);
    }
    status_known && info.total_sectors > 0
}

// The kernel updates diskseq on media changes, so polling need not wake the drive.
// A manual refresh or a pre-burn check always queries the drive directly.
static REPORTS: Mutex<Vec<(u64, OpticalDriveInfo)>> = Mutex::new(Vec::new());

pub fn list(force: bool) -> Vec<OpticalDriveInfo> {
    let Ok(dir) = std::fs::read_dir("/sys/class/block") else { return Vec::new() };
    let mut reports = REPORTS.lock().unwrap_or_else(|e| e.into_inner());
    let mut drives = Vec::new();
    let mut next = Vec::new();
    for e in dir.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if !name.starts_with("sr") {
            continue;
        }
        let id = format!("/dev/{name}");
        let seq = std::fs::read_to_string(e.path().join("diskseq")).ok().and_then(|s| s.trim().parse::<u64>().ok());
        if !force {
            if let Some((n, d)) = reports.iter().find(|(n, d)| Some(*n) == seq && d.id == id) {
                drives.push(d.clone());
                next.push((*n, d.clone()));
                continue;
            }
        }
        let read = |f: &str| std::fs::read_to_string(e.path().join("device").join(f)).unwrap_or_default().trim().to_string();
        let mut info = OpticalDriveInfo {
            id,
            vendor: read("vendor"),
            product: read("model"),
            revision: read("rev"),
            media_type: "None".into(),
            ..Default::default()
        };
        // O_NONBLOCK lets us open an empty drive or a blank disc without pulling the tray shut.
        if let Ok(file) = std::fs::File::options().read(true).custom_flags(libc::O_NONBLOCK).open(&info.id) {
            let mut drive = LinuxDrive { file, epoch: Instant::now() };
            let cacheable = probe(&mut info, |cmd, len| drive.query(cmd, len));
            if !info.probing && !info.is_blank && super::can_rewrite(&info.media_type) {
                info.overwrite_id = seq.map(|n| format!("{}:{n}", info.id));
            }
            if let Some(n) = seq.filter(|_| cacheable) {
                next.push((n, info.clone()));
            }
        }
        drives.push(info);
    }
    *reports = next;
    drives
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drive::{decorate, DiscUse};

    fn report(profile: u16, mut reply: impl FnMut(&[u8]) -> Vec<u8>) -> OpticalDriveInfo {
        let mut info = OpticalDriveInfo { media_type: "None".into(), ..Default::default() };
        probe(&mut info, |cdb, len| {
            if cdb == mmc::GET_CURRENT_PROFILE {
                let mut config = vec![0; 8];
                config[6..8].copy_from_slice(&profile.to_be_bytes());
                return config;
            }
            let mut data = reply(cdb);
            data.truncate(len);
            data
        });
        decorate(vec![info]).pop().unwrap()
    }

    #[test]
    fn an_unsupported_disc_is_not_an_empty_tray() {
        let empty = report(0, |_| unreachable!());
        assert!(!empty.media_present);
        assert_eq!(empty.disc, DiscUse::None);
        for profile in [0x000a, 0x002b, 0x0041, 0xffff] {
            let d = report(profile, |_| unreachable!());
            assert!(d.media_present);
            assert_eq!(d.disc, DiscUse::Unsupported);
        }
    }

    #[test]
    fn a_recorded_dvd_plus_rw_offers_the_whole_disc_and_its_write_speeds() {
        // Relevant fields from an SU-208GB's replies for a recorded DVD+RW.
        let d = report(0x001a, |cdb| match cdb[0] {
            0x51 => vec![0, 32, 0x1e, 1, 1, 1, 1, 0x21, 0, 0, 0, 0],
            0x25 => vec![0, 0x23, 0x05, 0x3f, 0, 0, 8, 0],
            0xad => {
                let mut b = vec![0; 23];
                b.extend_from_slice(b"MKM\0\0\0\0\0A02");
                b
            }
            0xac => {
                let mut b = vec![0; 40];
                b[3] = 36;
                b[20..24].copy_from_slice(&5540u32.to_be_bytes());
                b[36..40].copy_from_slice(&3324u32.to_be_bytes());
                b
            }
            _ => unreachable!(),
        });
        assert_eq!(d.media_type, "DVD+RW");
        assert_eq!(d.media_id, "MKM A02");
        assert_eq!(d.total_sectors, 2_295_104);
        assert_eq!(d.disc, DiscUse::Erasable);
        assert!(d.rewritable);
        assert_eq!(d.image_sectors, 2_295_104);
        assert_eq!(d.write_speeds, [2, 4]);
        assert_eq!(d.max_write_speed, 4);
    }

    #[test]
    fn only_a_known_dvd_plus_rw_can_be_reused() {
        let recorded = |profile| report(profile, |cdb| if cdb[0] == 0x51 { vec![0, 32, 0x1e] } else { vec![] });
        for profile in [0x0013, 0x0014, 0x001b, 0x0011, 0x0009] {
            let d = recorded(profile);
            assert_eq!(d.disc, DiscUse::Written);
            assert!(!d.rewritable && d.write_speeds.is_empty());
            assert_eq!(d.image_sectors, 0);
        }
        let unknown = report(0x001a, |_| Vec::new());
        assert!(unknown.probing && !unknown.disc.burnable());
        let blank = report(0x001a, |cdb| if cdb[0] == 0x51 { vec![0, 32, 0x10] } else { vec![] });
        assert!(blank.rewritable && blank.is_blank);
        assert_eq!(blank.disc, DiscUse::Blank);
        assert!(blank.overwrite_id.is_none());
    }

    #[test]
    fn blank_cd_uses_the_open_tracks_free_space_and_drive_speeds() {
        let d = report(0x0009, |cdb| match cdb[0] {
            0x51 => vec![0, 32, 0, 1, 1, 1, 1, 0, 0, 0, 0, 0],
            0x52 => {
                assert_eq!(cdb, mmc::read_track_info(1, 40));
                let mut b = vec![0; 16];
                b.extend_from_slice(&359_849u32.to_be_bytes());
                b
            }
            0xac => {
                let mut b = vec![0; 40];
                b[3] = 36;
                b[20..24].copy_from_slice(&4234u32.to_be_bytes());
                b[36..40].copy_from_slice(&2822u32.to_be_bytes());
                b
            }
            _ => unreachable!(),
        });
        assert_eq!(d.disc, DiscUse::Blank);
        assert_eq!(d.total_sectors, 359_849);
        assert_eq!(d.image_sectors, 359_849 - crate::media::CD_MARGIN_SECTORS);
        assert_eq!(d.write_speeds, [16, 24]);
        assert_eq!(d.max_write_speed, 24);
    }

    #[test]
    fn missing_or_invalid_status_never_means_blank() {
        for status in [vec![], vec![0, 32], vec![0; 34], vec![0, 32, 1]] {
            let d = report(0x0011, |cdb| if cdb[0] == 0x51 { status.clone() } else { Vec::new() });
            assert_eq!(d.disc, DiscUse::Written);
            assert!(!d.is_blank);
        }
    }
}
