use crate::media::LoadedImage;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use std::collections::{HashMap, HashSet};
use std::io::{self, Write};

const MAX_CACHED_TERMINAL_IMAGES: usize = 40;
const CHUNK_SIZE: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesiredPlacement {
    pub key: String,
    pub placement_id: u32,
    /// 0-based terminal screen coordinates
    pub screen_x: u16,
    pub screen_y: u16,
    /// Destination cell size
    pub cols: u16,
    pub rows: u16,
    /// Source crop rectangle in pixels (for smooth top/bottom viewport clipping!)
    pub src_y: u32,
    pub src_h: u32,
}

#[derive(Debug, Clone)]
struct UploadedImage {
    image_id: u32,
    last_used: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ActivePlacement {
    image_id: u32,
    screen_x: u16,
    screen_y: u16,
    cols: u16,
    rows: u16,
    src_y: u32,
    src_h: u32,
}

/// Stateful Kitty Graphics Protocol renderer (supports Kitty, Ghostty, Retty, WezTerm, etc.).
///
/// Uses standard `a=t` (transmit once) + `a=p` (place with `x,y,w,h` pixel source crop and `C=1`)
/// so images scroll smoothly and clip cleanly at viewport boundaries without depending on optional
/// Unicode placeholder extensions.
pub struct KittyRenderer {
    next_image_id: u32,
    use_counter: u64,
    uploaded: HashMap<String, UploadedImage>,
    active: HashMap<u32, ActivePlacement>,
}

impl KittyRenderer {
    pub fn new() -> Self {
        Self {
            next_image_id: 1,
            use_counter: 0,
            uploaded: HashMap::new(),
            active: HashMap::new(),
        }
    }

    /// Query pixel dimensions of a single terminal character cell.
    pub fn query_cell_px() -> (u16, u16) {
        if let Ok(ws) = crossterm::terminal::window_size()
            && ws.columns > 0
            && ws.rows > 0
            && ws.width > 0
            && ws.height > 0
        {
            let cw = (ws.width / ws.columns).clamp(4, 64);
            let ch = (ws.height / ws.rows).clamp(8, 128);
            return (cw, ch);
        }
        (10, 20)
    }

    /// Synchronize visible Kitty placements with the terminal after `terminal.draw(...)`.
    pub fn sync_placements<W: Write>(
        &mut self,
        writer: &mut W,
        desired: &[DesiredPlacement],
        loaded: &HashMap<String, LoadedImage>,
    ) -> io::Result<()> {
        if desired.is_empty() {
            if !self.active.is_empty() {
                self.clear_active_placements(writer)?;
            }
            return Ok(());
        }

        let desired_pids: HashSet<u32> = desired.iter().map(|d| d.placement_id).collect();
        let mut wrote_anything = false;

        // 1. Delete placements that are no longer visible
        let stale_pids: Vec<u32> = self
            .active
            .keys()
            .copied()
            .filter(|pid| !desired_pids.contains(pid))
            .collect();
        for pid in stale_pids {
            if let Some(old) = self.active.remove(&pid) {
                write!(
                    writer,
                    "\x1b_Ga=d,d=i,i={},p={},q=2\x1b\\",
                    old.image_id, pid
                )?;
                wrote_anything = true;
            }
        }

        // 2. Transmit any newly visible images and place changed placements
        let mut cursor_saved = false;
        for d in desired {
            let Some(img) = loaded.get(&d.key) else {
                continue;
            };
            if img.width == 0 || img.height == 0 || d.cols == 0 || d.rows == 0 || d.src_h == 0 {
                continue;
            }

            self.use_counter += 1;
            let image_id = if let Some(entry) = self.uploaded.get_mut(&d.key) {
                entry.last_used = self.use_counter;
                entry.image_id
            } else {
                self.evict_if_needed(writer)?;
                let id = self.next_image_id;
                self.next_image_id = self.next_image_id.saturating_add(1).max(1);
                transmit_png(writer, id, &img.png_bytes)?;
                wrote_anything = true;
                self.uploaded.insert(
                    d.key.clone(),
                    UploadedImage {
                        image_id: id,
                        last_used: self.use_counter,
                    },
                );
                id
            };

            let target = ActivePlacement {
                image_id,
                screen_x: d.screen_x,
                screen_y: d.screen_y,
                cols: d.cols,
                rows: d.rows,
                src_y: d.src_y.min(img.height.saturating_sub(1)),
                src_h: d.src_h.min(img.height.saturating_sub(d.src_y)),
            };

            if self.active.get(&d.placement_id) == Some(&target) {
                continue;
            }

            // If replacing an existing placement at a different position/crop, delete old first
            if let Some(old) = self.active.get(&d.placement_id) {
                write!(
                    writer,
                    "\x1b_Ga=d,d=i,i={},p={},q=2\x1b\\",
                    old.image_id, d.placement_id
                )?;
            }

            if !cursor_saved {
                // Save cursor position so Ratatui's composer cursor stays intact
                write!(writer, "\x1b7")?;
                cursor_saved = true;
            }

            // Move to 1-based (row, col) and place with C=1 (do not move cursor)
            write!(
                writer,
                "\x1b[{};{}H\x1b_Ga=p,i={},p={},x=0,y={},w={},h={},c={},r={},C=1,q=2\x1b\\",
                target.screen_y + 1,
                target.screen_x + 1,
                target.image_id,
                d.placement_id,
                target.src_y,
                img.width,
                target.src_h.max(1),
                target.cols,
                target.rows
            )?;
            self.active.insert(d.placement_id, target);
            wrote_anything = true;
        }

        if cursor_saved {
            write!(writer, "\x1b8")?;
        }
        if wrote_anything {
            writer.flush()?;
        }

        Ok(())
    }

    pub fn clear_active_placements<W: Write>(&mut self, writer: &mut W) -> io::Result<()> {
        if self.active.is_empty() {
            return Ok(());
        }
        // Delete all visible placements while keeping uploaded image cache in terminal memory
        write!(writer, "\x1b_Ga=d,d=a,q=2\x1b\\")?;
        writer.flush()?;
        self.active.clear();
        Ok(())
    }

    pub fn clear_all<W: Write>(&mut self, writer: &mut W) -> io::Result<()> {
        write!(writer, "\x1b_Ga=d,d=A,q=2\x1b\\")?;
        writer.flush()?;
        self.active.clear();
        self.uploaded.clear();
        Ok(())
    }

    fn evict_if_needed<W: Write>(&mut self, writer: &mut W) -> io::Result<()> {
        if self.uploaded.len() < MAX_CACHED_TERMINAL_IMAGES {
            return Ok(());
        }
        let active_ids: HashSet<u32> = self.active.values().map(|a| a.image_id).collect();
        let victim = self
            .uploaded
            .iter()
            .filter(|(_, v)| !active_ids.contains(&v.image_id))
            .min_by_key(|(_, v)| v.last_used)
            .map(|(k, v)| (k.clone(), v.image_id));

        if let Some((key, id)) = victim {
            write!(writer, "\x1b_Ga=d,d=I,i={},q=2\x1b\\", id)?;
            self.uploaded.remove(&key);
        }
        Ok(())
    }
}

fn transmit_png<W: Write>(writer: &mut W, image_id: u32, png_bytes: &[u8]) -> io::Result<()> {
    let encoded = BASE64.encode(png_bytes);
    let bytes = encoded.as_bytes();
    if bytes.is_empty() {
        return Ok(());
    }

    let mut offset = 0usize;
    let mut first = true;
    while offset < bytes.len() {
        let end = (offset + CHUNK_SIZE).min(bytes.len());
        let more = if end < bytes.len() { 1 } else { 0 };
        let chunk = &encoded[offset..end];

        if first {
            write!(
                writer,
                "\x1b_Ga=t,f=100,t=d,i={},q=2,m={};{}\x1b\\",
                image_id, more, chunk
            )?;
            first = false;
        } else {
            write!(writer, "\x1b_Gm={};{}\x1b\\", more, chunk)?;
        }
        offset = end;
    }
    Ok(())
}
