// SPDX-License-Identifier: MIT OR Apache-2.0
//! Join concurrent loaders during the SQLite open and schema check. The first
//! worker leads, with no timer on a single request. Different albums never wait
//! on one another. Only the leader owns a handle, and drops it before replying.
use super::{Access, BATCH, Hit, Key, open, read_on, valid, write_on};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Default)]
pub(in crate::thumb_cache) struct Requests {
    reads: Queue<Read>,
    writes: Queue<Write>,
}

struct File {
    path: PathBuf,
    size: i64,
    modified: i64,
}

impl File {
    fn new(key: &Key<'_>) -> Self {
        Self {
            path: key.path.to_owned(),
            size: key.size,
            modified: key.modified,
        }
    }

    fn key(&self, database: &std::path::Path) -> Key<'_> {
        Key {
            path: &self.path,
            name: self
                .path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or_default(),
            database: database.to_owned(),
            size: self.size,
            modified: self.modified,
        }
    }
}

type Read = (File, flume::Sender<Option<Hit>>);
type Write = (File, u32, Arc<[u8]>, flume::Sender<()>);
type Queue<T> = Mutex<HashMap<PathBuf, Vec<T>>>;

// A ticket removes the queue even if opening the database fails or panics.
// Dropping the senders wakes all followers with a cache miss.
struct Ticket<'a, T> {
    queue: &'a Queue<T>,
    path: &'a std::path::Path,
    active: bool,
    overflow: Option<T>,
}

impl<'a, T> Ticket<'a, T> {
    fn join(queue: &'a Queue<T>, key: &'a Key<'_>, request: T) -> Option<Self> {
        let path = &key.database;
        let mut queues = queue.lock();
        let group = queues.entry(path.clone()).or_default();
        if group.len() == BATCH {
            // A full batch belongs to another worker. Serve this one directly.
            return Some(Self {
                queue,
                path,
                active: false,
                overflow: Some(request),
            });
        }
        group.push(request);
        let first = group.len() == 1;
        drop(queues);
        if !first {
            return None;
        }
        Some(Self {
            queue,
            path,
            active: true,
            overflow: None,
        })
    }

    fn take(mut self) -> Vec<T> {
        if let Some(request) = self.overflow.take() {
            return vec![request];
        }
        self.active = false;
        self.queue.lock().remove(self.path).unwrap_or_default()
    }
}

impl<T> Drop for Ticket<'_, T> {
    fn drop(&mut self) {
        if self.active {
            self.queue.lock().remove(self.path);
        }
    }
}

impl Requests {
    pub(in crate::thumb_cache) fn read(&self, key: &Key<'_>) -> Option<Hit> {
        let (tx, rx) = flume::bounded(1);
        if let Some(ticket) = Ticket::join(&self.reads, key, (File::new(key), tx)) {
            let db = open(&key.database, Access::Read)?;
            let group = ticket.take();
            let keys: Vec<_> = group
                .iter()
                .map(|(file, _)| file.key(&key.database))
                .collect();
            let hits = read_on(&db, &keys.iter().collect::<Vec<_>>());
            drop(db);
            for ((_, reply), hit) in group.into_iter().zip(hits) {
                let _ = reply.send(hit);
            }
        }
        rx.recv().ok().flatten()
    }

    pub(in crate::thumb_cache) fn write(&self, key: &Key<'_>, pixels: u32, bytes: Arc<[u8]>) {
        if !valid(&key.database, &(key, pixels, &bytes)) {
            return;
        }
        let (tx, rx) = flume::bounded(1);
        if let Some(ticket) = Ticket::join(&self.writes, key, (File::new(key), pixels, bytes, tx)) {
            let Some(mut db) = open(&key.database, Access::Create) else {
                return;
            };
            let group = ticket.take();
            let keys: Vec<_> = group
                .iter()
                .map(|entry| entry.0.key(&key.database))
                .collect();
            let entries: Vec<_> = keys
                .iter()
                .zip(&group)
                .map(|(key, (_, px, data, _))| (key, *px, data.as_ref()))
                .collect();
            let _ = write_on(&mut db, &entries, true);
            drop(db);
            // Dropping the group's senders signals completion even on failure.
        } else {
            let _ = rx.recv();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, time::Duration};

    #[test]
    fn joining_a_batch_never_holds_other_albums_or_loses_a_reply() {
        let queue = Queue::default();
        let dirs = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
        let path = dirs[0].path().join("photo.jpg");
        let other = dirs[1].path().join("photo.jpg");
        let first = Key::new(&path, 4, std::time::UNIX_EPOCH).unwrap();
        let second = Key::new(&other, 4, std::time::UNIX_EPOCH).unwrap();
        let leader = Ticket::join(&queue, &first, 1).unwrap();
        assert!(Ticket::join(&queue, &first, 2).is_none());
        let next = Ticket::join(&queue, &second, 3).unwrap();
        assert_eq!(next.take(), [3]);
        assert_eq!(leader.take(), [1, 2]);

        let (tx, rx) = flume::bounded::<()>(1);
        let waiting = Queue::default();
        let failing = Ticket::join(&waiting, &first, tx.clone()).unwrap();
        assert!(Ticket::join(&waiting, &first, tx).is_none());
        drop(failing);
        assert!(matches!(
            rx.recv_timeout(Duration::from_secs(1)),
            Err(flume::RecvTimeoutError::Disconnected)
        ));
        assert!(waiting.lock().is_empty());
    }

    #[test]
    fn concurrent_photo_loaders_close_the_database_before_returning() {
        let dir = tempfile::tempdir().unwrap();
        let requests = Requests::default();
        let barrier = std::sync::Barrier::new(BATCH);
        let paths: Vec<_> = (0..BATCH)
            .map(|i| dir.path().join(format!("{i}.png")))
            .collect();
        std::thread::scope(|scope| {
            for path in &paths {
                let (requests, barrier) = (&requests, &barrier);
                scope.spawn(move || {
                    fs::write(path, b"image").unwrap();
                    let key =
                        Key::new(path, 5, path.metadata().unwrap().modified().unwrap()).unwrap();
                    barrier.wait();
                    requests.write(&key, 192, Arc::from(key.name.as_bytes()));
                });
            }
        });
        for path in &paths {
            let key = Key::new(path, 5, path.metadata().unwrap().modified().unwrap()).unwrap();
            assert_eq!(
                requests.read(&key),
                Some((192, key.name.as_bytes().to_vec()))
            );
        }
        let db = dir.path().join(".photoview.db");
        fs::rename(&db, dir.path().join("moved.db")).unwrap();
        let path = &paths[0];
        let key = Key::new(path, 5, path.metadata().unwrap().modified().unwrap()).unwrap();
        assert!(requests.read(&key).is_none());
        assert!(!db.exists());
    }
}
