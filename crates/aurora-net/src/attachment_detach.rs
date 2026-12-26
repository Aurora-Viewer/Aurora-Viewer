// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Second Life viewer] newview/llagentwearables.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/llselectmgr.cpp, newview/llselectmgr.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! ObjectDetach following LLSelectMgr::sendDetach (llselectmgr.cpp, LGPL 2.1)
//! and LLAgentWearables::userRemoveMultipleAttachments (llagentwearables.cpp,
//! LGPL 2.1), which takes several attachments off with one message.
//! Simulator-local roots can be detached without an inventory record, for
//! temporary attachments and recovery of ordinary attachments with stale items.
use aurora_msg::msgs::{ObjectDetach, object_detach};
use uuid::Uuid;

/// MAX_OBJECTS_PER_PACKET (llselectmgr.cpp): the block count is one byte. An
/// avatar wears far fewer, so this is one message in practice.
const MAX_OBJECTS: usize = 254;

/// One ObjectDetach for all the objects.
pub(crate) fn packets(agent: Uuid, session: Uuid, local_ids: &[u32]) -> impl Iterator<Item = ObjectDetach> {
    local_ids.chunks(MAX_OBJECTS).map(move |ids| {
        let mut packet = ObjectDetach::default();
        packet.agent_data.agent_id = agent;
        packet.agent_data.session_id = session;
        packet.object_data = ids.iter().map(|id| object_detach::ObjectData { object_local_id: *id }).collect();
        packet
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_msg::Msg;

    fn sent(local_ids: &[u32]) -> Vec<Vec<u32>> {
        packets(Uuid::from_u128(1), Uuid::from_u128(2), local_ids)
            .map(|packet| {
                let mut writer = aurora_msg::Writer::default();
                packet.encode_body(&mut writer);
                let decoded = ObjectDetach::decode(&writer.buf).unwrap();
                assert_eq!(decoded.agent_data.agent_id, Uuid::from_u128(1));
                assert_eq!(decoded.agent_data.session_id, Uuid::from_u128(2));
                decoded.object_data.iter().map(|o| o.object_local_id).collect()
            })
            .collect()
    }

    #[test]
    fn rlva_temporary_detach_encodes_the_object_local_id_without_an_inventory_item() {
        assert_eq!(sent(&[999]), [vec![999]]);
    }

    #[test]
    fn several_attachments_come_off_with_one_message() {
        assert_eq!(sent(&[7, 8, 9]), [vec![7, 8, 9]]);
        assert!(sent(&[]).is_empty(), "nothing to take off, nothing sent");
        let many: Vec<u32> = (0..300).collect();
        let sent = sent(&many);
        assert_eq!(sent.iter().map(Vec::len).collect::<Vec<_>>(), [254, 46]);
        assert_eq!(sent.concat(), many);
    }
}
