//! When BC7 harms a texture: when it harms one of its levels, that is when more
//! than one in a hundred of the blocks looked at are *off*. A block is off when
//! a texel has a colour off by more than 16 levels as its alpha shows it, or an
//! alpha off by more than 16. Looked at: the blocks that the level fills, all of
//! them up to 1024, then one in four; a level of fewer than 64 always passes.
//!
//! The encoder knows the exact error of every block that it writes: nothing is
//! read back, and the check costs nothing. The tests hold its count against a
//! reader of blocks.

/// Which blocks of a level are looked at.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Looked {
    /// Columns and rows of blocks that the level fills; 0 when none is looked at.
    columns: u32,
    rows: u32,
    all: bool,
}

impl Looked {
    pub(crate) const NONE: Looked = Looked {
        columns: 0,
        rows: 0,
        all: true,
    };

    /// Those of a level of `width` by `height` texels.
    pub(crate) fn at(width: u32, height: u32) -> Self {
        let (columns, rows) = (width / 4, height / 4);
        match u64::from(columns) * u64::from(rows) {
            0..64 => Looked::NONE,
            blocks => Looked {
                columns,
                rows,
                all: blocks <= 1024,
            },
        }
    }

    #[inline(always)]
    pub(crate) fn has(self, column: u32, row: u32) -> bool {
        column < self.columns && row < self.rows && (self.all || (column + 2 * row).is_multiple_of(4))
    }

    pub(crate) fn is_none(self) -> bool {
        self.columns == 0
    }

    /// How many of them may be off.
    pub(crate) fn may_be_off(self) -> u32 {
        let (columns, rows) = (u64::from(self.columns), u64::from(self.rows));
        let looked = if self.all {
            columns * rows
        } else {
            // one column in four, from the first on even rows and from the third on odd ones
            rows.div_ceil(2) * columns.div_ceil(4) + rows / 2 * ((columns + 1) / 4)
        };
        (looked / 100) as u32
    }
}
