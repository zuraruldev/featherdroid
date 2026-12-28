use anyhow::{Result, ensure};
use std::{fs::File, os::unix::fs::FileExt};

const PAGE: usize = 4096;
const PAGE_U64: u64 = PAGE as u64;
const MAX_SIZE: u64 = 16 << 30;
const MAX_OVERLAY_PAGES: usize = (512 << 20) / PAGE;

struct Overlay {
    file: File,
    dirty: Vec<bool>,
    count: usize,
    max_pages: usize,
}

pub struct Backing<'a> {
    base: &'a File,
    size: u64,
    overlay: Option<Overlay>,
}
impl<'a> Backing<'a> {
    pub fn direct(base: &'a File) -> Result<Self> {
        let meta = base.metadata()?;
        let size = meta.len();
        ensure!(
            meta.is_file()
                && (PAGE_U64..=MAX_SIZE).contains(&size)
                && size.is_multiple_of(PAGE_U64),
            "invalid block image size or type"
        );
        Ok(Self {
            base,
            size,
            overlay: None,
        })
    }
    pub fn overlay(base: &'a File) -> Result<Self> {
        Self::overlay_in(base, None)
    }
    pub fn overlay_in(base: &'a File, dir: Option<&std::path::Path>) -> Result<Self> {
        Self::overlay_with_cap(base, dir, MAX_OVERLAY_PAGES)
    }
    pub(crate) fn overlay_with_cap(
        base: &'a File,
        dir: Option<&std::path::Path>,
        max_pages: usize,
    ) -> Result<Self> {
        let disk = Self::direct(base)?;
        let pages = usize::try_from(disk.size / PAGE_U64)?;
        let file = match dir {
            Some(d) => tempfile::tempfile_in(d)?,
            None => tempfile::tempfile()?,
        };
        Ok(Self {
            overlay: Some(Overlay {
                file,
                dirty: vec![false; pages],
                count: 0,
                max_pages,
            }),
            ..disk
        })
    }
    pub fn size(&self) -> u64 {
        self.size
    }
    fn bounds(&self, pos: u64, len: usize) -> Result<()> {
        ensure!(
            pos.checked_add(len as u64)
                .is_some_and(|end| end <= self.size),
            "block access outside image"
        );
        Ok(())
    }
    pub fn read(&self, pos: u64, buf: &mut [u8]) -> Result<()> {
        self.bounds(pos, buf.len())?;
        let Some(overlay) = &self.overlay else {
            return Ok(self.base.read_exact_at(buf, pos)?);
        };
        let mut start = pos;
        let mut remaining = buf;
        while !remaining.is_empty() {
            let page = usize::try_from(start / PAGE_U64)?;
            let offset = (start % PAGE_U64) as usize;
            let n = (PAGE - offset).min(remaining.len());
            let (chunk, rest) = remaining.split_at_mut(n);
            let source = if overlay.dirty[page] {
                &overlay.file
            } else {
                self.base
            };
            source.read_exact_at(chunk, start)?;
            remaining = rest;
            start += n as u64;
        }
        Ok(())
    }
    pub fn write(&mut self, pos: u64, buf: &[u8]) -> Result<()> {
        self.bounds(pos, buf.len())?;
        let Some(overlay) = &mut self.overlay else {
            return Ok(self.base.write_all_at(buf, pos)?);
        };
        let mut start = pos;
        let mut remaining = buf;
        while !remaining.is_empty() {
            let page = usize::try_from(start / PAGE_U64)?;
            let offset = (start % PAGE_U64) as usize;
            let n = (PAGE - offset).min(remaining.len());
            if !overlay.dirty[page] {
                ensure!(
                    overlay.count < overlay.max_pages,
                    "temporary overlay exceeds limit"
                );
                if n != PAGE {
                    let mut old = [0; PAGE];
                    let page_start = (page as u64) * PAGE_U64;
                    self.base.read_exact_at(&mut old, page_start)?;
                    overlay.file.write_all_at(&old, page_start)?;
                }
            }
            overlay.file.write_all_at(&remaining[..n], start)?;
            if !overlay.dirty[page] {
                overlay.dirty[page] = true;
                overlay.count += 1;
            }
            remaining = &remaining[n..];
            start += n as u64;
        }
        Ok(())
    }
    pub fn flush(&self) -> Result<()> {
        let file = self.overlay.as_ref().map_or(self.base, |o| &o.file);
        Ok(file.sync_data()?)
    }
}
