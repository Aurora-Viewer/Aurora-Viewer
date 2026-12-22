//! The GPU order is a permutation of intact triangles. Record the change
//! in triangle number relative to the successor of the preceding triangle.
//! Neighbouring strips are usually one byte per triangle.

fn write_delta(out: &mut Vec<u8>, next: &mut i32, current: u32) {
    let delta = current as i32 - *next;
    *next = current as i32 + 1;
    let code = ((delta << 1) ^ (delta >> 31)) as u32;
    match code {
        0..192 => out.push(code as u8),
        192..0x3f00 => out.extend_from_slice(&[192 + (code >> 8) as u8, code as u8]),
        _ => {
            out.push(255);
            out.extend_from_slice(&code.to_le_bytes());
        }
    }
}

/// The native sorter already knows this permutation. Use its bounded
/// triangle IDs directly and avoid rebuilding adjacency lists.
pub(super) fn write_ids(out: &mut Vec<u8>, ids: &[u32]) {
    let mut next = 0;
    for &id in ids {
        write_delta(out, &mut next, id);
    }
}

/// Consume one matching triangle per output triangle. The last corner
/// indexes short lists even on regular fans. Bound the total search:
/// a hostile face with many collisions can use the plain cache instead.
pub(super) fn write(out: &mut Vec<u8>, before: &[u16], after: &[u16], vertices: usize) -> Option<()> {
    let source = before.as_chunks::<3>().0;
    let mut budget = source.len() * 8;
    let mut heads = vec![u32::MAX; vertices];
    let mut links = vec![u32::MAX; source.len()];
    for (i, t) in source.iter().enumerate().rev() {
        let head = heads.get_mut(usize::from(t[2]))?;
        links[i] = std::mem::replace(head, i as u32);
    }
    let mut next = 0i32;
    for t in after.as_chunks::<3>().0 {
        let head = heads.get_mut(usize::from(t[2]))?;
        let mut current = *head;
        let mut previous = u32::MAX;
        loop {
            let at = current as usize;
            if source.get(at)? == t {
                if previous == u32::MAX {
                    *head = links[at];
                } else {
                    links[previous as usize] = links[at];
                }
                break;
            }
            budget = budget.checked_sub(1)?;
            previous = current;
            current = links[at];
        }
        write_delta(out, &mut next, current);
    }
    Some(())
}

/// Each input triangle must occur exactly once, including duplicate
/// triangles and degenerate ones. Its corner order never changes.
pub(super) fn read(original: &[u16], mut data: &[u8]) -> Option<Vec<u16>> {
    let source = original.as_chunks::<3>().0;
    let mut seen = vec![false; source.len()];
    let mut out = Vec::with_capacity(original.len());
    let mut next = 0u32;
    for _ in source {
        let (&head, rest) = data.split_first()?;
        data = rest;
        let code = match head {
            0..192 => u32::from(head),
            192..255 => {
                let (&b, rest) = data.split_first()?;
                data = rest;
                (u32::from(head - 192) << 8) | u32::from(b)
            }
            255 => {
                let (word, rest) = data.split_first_chunk::<4>()?;
                data = rest;
                u32::from_le_bytes(*word)
            }
        };
        let delta = (code >> 1) ^ 0u32.wrapping_sub(code & 1);
        let index = next.wrapping_add(delta) as usize;
        if std::mem::replace(seen.get_mut(index)?, true) {
            return None;
        }
        out.extend_from_slice(&source[index]);
        next = index as u32 + 1;
    }
    data.is_empty().then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_jumps_and_repeated_corners_preserve_every_triangle() {
        let count = 70_000usize;
        let mut tris: Vec<_> = (0..count).map(|i| [i as u16, (i >> 16) as u16, i as u16]).collect();
        tris[5] = tris[3];
        let mut ids: Vec<_> = (0..count as u32).collect();
        ids.rotate_right(3);
        ids.swap(24, 136);
        ids.swap(3, count / 2);
        let reordered: Vec<_> = ids.iter().map(|&id| tris[id as usize]).collect();
        let mut traced = Vec::new();
        write_ids(&mut traced, &ids);
        assert_eq!(read(tris.as_flattened(), &traced).unwrap(), reordered.as_flattened());
        let mut data = Vec::new();
        write(&mut data, tris.as_flattened(), reordered.as_flattened(), 65536).unwrap();
        assert_eq!(read(tris.as_flattened(), &data).unwrap(), reordered.as_flattened());
        data.pop();
        assert!(read(tris.as_flattened(), &data).is_none());
    }

    #[test]
    fn reject_invalid_permutations_and_limit_work_on_fans() {
        let original = [0, 0, 1, 0, 1, 2];
        assert_eq!(read(&original, &[0, 0]).unwrap(), original);
        for bad in [&[0, 1][..], &[0, 2], &[0, 0, 0], &[192], &[255, 0, 0], &[1, 0]] {
            assert!(read(&original, bad).is_none());
        }
        let fan: Vec<_> = (0..200u16).map(|i| [i, i + 1, 0]).collect();
        let mut reversed = fan.clone();
        reversed.reverse();
        assert!(write(&mut Vec::new(), fan.as_flattened(), reversed.as_flattened(), 201).is_none());
    }
}
