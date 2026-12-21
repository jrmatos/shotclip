use std::fs::File;
use std::io;

use fd_lock::{RwLock, RwLockWriteGuard};

/// Held while this process is "the" instance; dropping it lets another instance start.
pub struct InstanceGuard(#[allow(dead_code)] RwLockWriteGuard<'static, File>);

/// Try to become the single running instance of `name`. `Ok(None)` if another one holds it.
pub fn single_instance(name: &str) -> io::Result<Option<InstanceGuard>> {
    let dir = dirs::runtime_dir().unwrap_or_else(std::env::temp_dir);
    let file = File::create(dir.join(format!("{name}.lock")))?;
    // leaked on purpose: the lock lives for the whole process, the guard decides when it's held
    let lock: &'static mut RwLock<File> = Box::leak(Box::new(RwLock::new(file)));
    match lock.try_write() {
        Ok(guard) => Ok(Some(InstanceGuard(guard))),
        Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(None),
        Err(e) => Err(e),
    }
}
