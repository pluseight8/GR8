// SPDX-License-Identifier: GPL-2.0-or-later
// Derived from Mutter 51.1's meta-workspace-manager.c and workspace.c.
// Upstream copyright and license notices are retained in the original files.

use super::workspace_manager_state::{LayoutParameters, WorkspaceManagerState};
use core::cmp::Ordering::{Equal, Greater, Less};
use core::ffi::{c_int, c_uint};
use core::mem::{MaybeUninit, size_of};
use core::num::NonZeroU32;
use core::ptr;

#[derive(Clone, Copy)]
struct GridSpec {
    rows: c_int,
    columns: c_int,
    workspaces: c_int,
    corner: c_uint,
    vertical: c_int,
}

impl GridSpec {
    fn new(layout: LayoutParameters, workspaces: c_int) -> Self {
        Self {
            rows: layout.rows,
            columns: layout.columns,
            workspaces,
            corner: layout.corner,
            vertical: layout.vertical,
        }
    }
}

enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

#[derive(Clone, Copy, Default)]
#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
#[repr(C)]
struct Cell {
    row: c_int,
    column: c_int,
}

struct Grid {
    rows: NonZeroU32,
    columns: NonZeroU32,
    area: c_int,
    workspaces: c_int,
    corner: Corner,
    vertical: bool,
}

impl Grid {
    fn new(spec: GridSpec) -> Option<Self> {
        let GridSpec {
            mut rows,
            mut columns,
            workspaces,
            corner,
            vertical,
        } = spec;
        if rows <= 0 && columns <= 0 {
            columns = workspaces;
            if columns == 0 {
                return None;
            }
        }
        if rows <= 0 {
            rows = workspaces.checked_div(columns)?
                + c_int::from(workspaces.checked_rem(columns)? > 0);
        }
        if columns <= 0 {
            columns =
                workspaces.checked_div(rows)? + c_int::from(workspaces.checked_rem(rows)? > 0);
        }
        let rows = rows.max(1);
        let columns = columns.max(1);
        let area = rows.checked_mul(columns)?;
        let corner = match corner {
            0 => Corner::TopLeft,
            1 => Corner::TopRight,
            2 => Corner::BottomLeft,
            3 => Corner::BottomRight,
            _ => return None,
        };
        Some(Self {
            rows: NonZeroU32::new(rows as u32)?,
            columns: NonZeroU32::new(columns as u32)?,
            area,
            workspaces,
            corner,
            vertical: vertical != 0,
        })
    }

    fn orient(&self, mut cell: Cell) -> Cell {
        if matches!(self.corner, Corner::BottomLeft | Corner::BottomRight) {
            cell.row = self.rows.get() as c_int - 1 - cell.row;
        }
        if matches!(self.corner, Corner::TopRight | Corner::BottomRight) {
            cell.column = self.columns.get() as c_int - 1 - cell.column;
        }
        cell
    }

    fn row_major_cell(&self, index: u32) -> Cell {
        Cell {
            row: (index / self.columns) as c_int,
            column: (index % self.columns) as c_int,
        }
    }

    fn position(&self, index: c_int) -> Cell {
        if !(0..self.area).contains(&index) {
            return Cell::default();
        }
        let cell = if self.vertical {
            let index = index as u32;
            Cell {
                row: (index % self.rows) as c_int,
                column: (index / self.rows) as c_int,
            }
        } else {
            self.row_major_cell(index as u32)
        };
        self.orient(cell)
    }

    fn workspace_at(&self, cell: Cell, current: c_int) -> c_int {
        let Cell { row, column } = self.orient(cell);
        let workspace = if self.vertical {
            column * self.rows.get() as c_int + row
        } else {
            row * self.columns.get() as c_int + column
        };
        // The reference leaves the current index in its cell even when
        // that index would otherwise be an empty cell in a ragged grid.
        if workspace < self.workspaces || workspace == current {
            workspace
        } else {
            -1
        }
    }

    fn neighbor(&self, current: c_int, direction: Motion, ltr: bool) -> Neighbor {
        let mut cell = self.position(current);
        let horizontal_step = if ltr { 1 } else { -1 };
        match direction {
            Motion::Up => cell.row -= 1,
            Motion::Down => cell.row += 1,
            Motion::Left => cell.column -= horizontal_step,
            Motion::Right => cell.column += horizontal_step,
            _ => {}
        }
        cell.row = cell.row.max(0).min(self.rows.get() as c_int - 1);
        cell.column = cell.column.max(0).min(self.columns.get() as c_int - 1);
        let index = self.workspace_at(cell, current);
        Neighbor {
            index: if index < 0 { current } else { index },
            cell,
        }
    }

    fn switch_direction(&self, from: c_int, to: c_int, rtl: bool) -> Motion {
        let from = self.position(from);
        let to = self.position(to);
        let mut horizontal = to.column.cmp(&from.column);
        if rtl {
            horizontal = horizontal.reverse();
        }
        match (to.row.cmp(&from.row), horizontal) {
            (Less, Less) => Motion::UpLeft,
            (Less, Equal) => Motion::Up,
            (Less, Greater) => Motion::UpRight,
            (Equal, Less) => Motion::Left,
            (Equal, Equal) => Motion::None,
            (Equal, Greater) => Motion::Right,
            (Greater, Less) => Motion::DownLeft,
            (Greater, Equal) => Motion::Down,
            (Greater, Greater) => Motion::DownRight,
        }
    }

    fn sound_direction(&self, from: c_int, to: c_int) -> Option<Motion> {
        if !(0..self.workspaces.min(self.area)).contains(&to) {
            return None;
        }
        let from = self.position(from);
        let to = self.position(to);
        // Upstream searches only the first n_workspaces cells in storage
        // order. Empty cells can put the destination beyond that limit.
        if to.row * self.columns.get() as c_int + to.column >= self.workspaces {
            return None;
        }
        // The sound is relative to physical movement, with horizontal
        // movement taking precedence over vertical movement.
        Some(match (to.column.cmp(&from.column), to.row.cmp(&from.row)) {
            (Less, _) => Motion::Left,
            (Greater, _) => Motion::Right,
            (Equal, Less) => Motion::Up,
            (Equal, Greater) => Motion::Down,
            (Equal, Equal) => Motion::None,
        })
    }
}

#[derive(Clone, Copy)]
#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
#[repr(i32)]
enum Motion {
    None = 0,
    Up = -1,
    Down = -2,
    Left = -3,
    Right = -4,
    UpLeft = -5,
    UpRight = -6,
    DownLeft = -7,
    DownRight = -8,
}

#[repr(C)]
struct Neighbor {
    index: c_int,
    cell: Cell,
}

#[repr(C)]
struct MaterializedLayout {
    rows: c_int,
    columns: c_int,
    grid: *mut c_int,
    area: c_int,
    current: Cell,
}

/// # Safety
///
/// The manager state is initialized and live on the compositor thread.
/// The synchronous allocator returns null or a unique writable array of the
/// requested number of C ints. Its storage is GLib-owned and the caller
/// frees it through the ordinary MetaWorkspaceLayout API.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_workspace_layout_build(
    state: *const WorkspaceManagerState,
    workspaces: c_int,
    current: c_int,
    allocate: unsafe extern "C" fn(usize) -> *mut c_int,
) -> MaterializedLayout {
    let empty = MaterializedLayout {
        rows: 0,
        columns: 0,
        grid: ptr::null_mut(),
        area: 0,
        current: Cell::default(),
    };
    // SAFETY: Read a copy before invoking the caller's allocator.
    let spec = GridSpec::new(unsafe { &*state }.layout(), workspaces);
    let Some(layout) = Grid::new(spec) else {
        return empty;
    };
    let count = layout.area as usize;
    if count > isize::MAX as usize / size_of::<c_int>() {
        return empty;
    }
    // SAFETY: Count and byte length are representable; C owns the allocation.
    let grid = unsafe { allocate(count) };
    if grid.is_null() {
        return empty;
    }
    // SAFETY: The allocator returned a unique array of this exact length.
    // MaybeUninit permits filling the uninitialized GLib allocation.
    let entries =
        unsafe { core::slice::from_raw_parts_mut(grid.cast::<MaybeUninit<c_int>>(), count) };
    for (index, entry) in entries.iter_mut().enumerate() {
        entry.write(layout.workspace_at(layout.row_major_cell(index as u32), current));
    }
    MaterializedLayout {
        rows: layout.rows.get() as c_int,
        columns: layout.columns.get() as c_int,
        grid,
        area: layout.area,
        current: layout.position(current),
    }
}

/// SAFETY: The manager state is initialized and live on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_workspace_layout_neighbor(
    state: *const WorkspaceManagerState,
    workspaces: c_int,
    current: c_int,
    direction: c_int,
    ltr: c_int,
) -> Neighbor {
    let direction = match direction {
        -1 => Motion::Up,
        -2 => Motion::Down,
        -3 => Motion::Left,
        -4 => Motion::Right,
        _ => Motion::None,
    };
    // SAFETY: This reads the live manager's layout and returns no borrow.
    let spec = GridSpec::new(unsafe { &*state }.layout(), workspaces);
    let Some(layout) = Grid::new(spec) else {
        return Neighbor {
            index: current,
            cell: Cell::default(),
        };
    };
    layout.neighbor(current, direction, ltr != 0)
}

/// SAFETY: The manager state is initialized and live on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_workspace_layout_switch_direction(
    state: *const WorkspaceManagerState,
    workspaces: c_int,
    from: c_int,
    to: c_int,
    rtl: c_int,
) -> c_int {
    // SAFETY: This reads the live manager's layout and returns no borrow.
    let spec = GridSpec::new(unsafe { &*state }.layout(), workspaces);
    Grid::new(spec).map_or(Motion::None, |layout| {
        layout.switch_direction(from, to, rtl != 0)
    }) as c_int
}

#[repr(C)]
struct SoundDirection {
    found: c_int,
    direction: c_int,
}

/// SAFETY: The manager state is initialized and live on the compositor thread.
#[unsafe(no_mangle)]
unsafe extern "C" fn gr8_workspace_layout_sound_direction(
    state: *const WorkspaceManagerState,
    workspaces: c_int,
    from: c_int,
    to: c_int,
) -> SoundDirection {
    // SAFETY: This reads the live manager's layout and returns no borrow.
    let spec = GridSpec::new(unsafe { &*state }.layout(), workspaces);
    let direction = Grid::new(spec).and_then(|layout| layout.sound_direction(from, to));
    SoundDirection {
        found: c_int::from(direction.is_some()),
        direction: direction.unwrap_or(Motion::None) as c_int,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(rows: i32, columns: i32, workspaces: i32, corner: u32, vertical: i32) -> GridSpec {
        GridSpec {
            rows,
            columns,
            workspaces,
            corner,
            vertical,
        }
    }

    #[test]
    fn preserves_corner_order_and_ragged_current_cell() {
        let grid = Grid::new(spec(-1, 3, 5, 3, 1)).unwrap();
        let row_major: [i32; 6] =
            core::array::from_fn(|index| grid.workspace_at(grid.row_major_cell(index as u32), 5));
        assert_eq!(row_major, [5, 3, 1, 4, 2, 0]);
        assert_eq!(grid.position(5), Cell { row: 0, column: 0 });
        assert_eq!(grid.workspace_at(Cell { row: 0, column: 0 }, 3), -1);
        assert_eq!(grid.position(6), Cell::default());
    }

    #[test]
    fn neighbor_keeps_diagonals_and_holes_and_mirrors_horizontal_navigation() {
        let grid = Grid::new(spec(2, 3, 5, 0, 0)).unwrap();
        assert_eq!(grid.neighbor(1, Motion::Right, true).index, 2);
        assert_eq!(grid.neighbor(1, Motion::Right, false).index, 0);
        assert_eq!(grid.neighbor(2, Motion::Down, true).index, 2);
        assert_eq!(grid.neighbor(0, Motion::Left, true).index, 0);
        assert_eq!(grid.neighbor(0, Motion::DownRight, true).index, 0);
    }

    #[test]
    fn direction_uses_layout_order_and_keeps_sound_physical() {
        let grid = Grid::new(spec(2, 3, 5, 0, 0)).unwrap();
        assert_eq!(grid.switch_direction(0, 4, false), Motion::DownRight);
        assert_eq!(grid.switch_direction(0, 4, true), Motion::DownLeft);
        assert_eq!(grid.switch_direction(4, 0, true), Motion::UpRight);
        assert_eq!(grid.sound_direction(0, 4), Some(Motion::Right));
        let ragged = Grid::new(spec(2, 3, 5, 3, 0)).unwrap();
        assert_eq!(ragged.sound_direction(1, 0), None);
        let undersized = Grid::new(spec(1, 2, 5, 0, 0)).unwrap();
        assert_eq!(undersized.sound_direction(0, 4), None);
    }

    #[test]
    fn guards_zero_divisors_overflow_and_unknown_corners() {
        assert!(Grid::new(spec(0, 0, 0, 0, 0)).is_none());
        assert!(Grid::new(spec(i32::MAX, 2, 1, 0, 0)).is_none());
        assert!(Grid::new(spec(1, 1, 1, u32::MAX, 0)).is_none());
        assert_eq!(Grid::new(spec(2, -1, 0, 0, 0)).unwrap().area, 2);
    }
}
