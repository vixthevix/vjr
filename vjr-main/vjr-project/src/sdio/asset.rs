

// Asset Arena for storing loaded files from SD into RAM.

pub struct AssetArena<'a> {
    arena:   &'a mut [u8],
    pointer: usize,
}

impl<'a> AssetArena<'a> {
    pub fn from(arena: &'a mut [u8]) -> Self {
        Self {
            arena,
            pointer: 0,
        }
    }

    pub fn alloc(&mut self, n: usize) -> Option<&mut [u8]> {
        let start = self.pointer;
        let end   = start.checked_add(n)?;
        // Gone beyond arena max?
        if end > self.arena.len() { return None; }

        // Update pointer and return byte slice
        self.pointer = end;
        Some(&mut self.arena[start..end])
    }
}
