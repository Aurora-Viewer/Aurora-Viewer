// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fscommon.cpp, newview/fscommon.h,
//   newview/fsfloaterplacedetails.cpp, newview/fsfloaterplacedetails.h
//     Copyright (c) 2012 Ansariel Hiller @ Second Life
//     originally LGPL 2.1 only
//   newview/fsconsoleutils.cpp, newview/fsconsoleutils.h,
//   newview/fspanelradar.cpp, newview/fsradar.cpp, newview/fsradar.h,
//   newview/fsradarentry.cpp, newview/fsradarentry.h
//     Copyright (c) 2013 Ansariel Hiller @ Second Life
//     originally LGPL 2.1 only
//   newview/fsfloaterim.cpp, newview/fsfloaterim.h,
//   newview/fsfloaterimcontainer.cpp, newview/fsfloaterimcontainer.h,
//   newview/fspanellogin.cpp, newview/fspanellogin.h, newview/llagent.cpp,
//   newview/llagent.h, newview/llagentcamera.cpp, newview/llagentcamera.h,
//   newview/llaisapi.cpp, newview/llaisapi.h, newview/llappviewer.cpp,
//   newview/llappviewer.h, newview/llavataractions.cpp,
//   newview/llavataractions.h, newview/llavatariconctrl.cpp,
//   newview/llavatariconctrl.h, llmessage/llavatarnamecache.cpp,
//   llmessage/llavatarnamecache.h, newview/llcallingcard.cpp,
//   newview/llcallingcard.h, newview/llchatservicehistory.cpp,
//   newview/llchatservicehistory.h, newview/llconversationlog.cpp,
//   newview/llconversationlog.h, llfilesystem/lldir.cpp, llfilesystem/lldir.h,
//   newview/llenvironment.cpp, newview/llenvironment.h,
//   newview/llfavoritesbar.cpp, newview/llfavoritesbar.h, llui/llfloater.cpp,
//   llui/llfloater.h, newview/llfloaterabout.cpp, newview/llfloaterabout.h,
//   newview/llfloateravatarwelcomepack.cpp,
//   newview/llfloateravatarwelcomepack.h, newview/llfloaterbuycurrency.cpp,
//   newview/llfloaterbuycurrency.h, newview/llfloaterbuyland.cpp,
//   newview/llfloaterbuyland.h, newview/llfloatercamera.cpp,
//   newview/llfloatercamera.h, newview/llfloaterconversationpreview.cpp,
//   newview/llfloaterconversationpreview.h,
//   newview/llfloatercreatelandmark.cpp, newview/llfloatercreatelandmark.h,
//   newview/llfloaterdestinations.cpp, newview/llfloaterdestinations.h,
//   newview/llfloaterdisplayname.cpp, newview/llfloaterdisplayname.h,
//   newview/llfloatereditextdaycycle.cpp, newview/llfloatereditextdaycycle.h,
//   newview/llfloaterexperienceprofile.cpp,
//   newview/llfloaterexperienceprofile.h,
//   newview/llfloaterfixedenvironment.cpp,
//   newview/llfloaterfixedenvironment.h, newview/llfloatergridstatus.cpp,
//   newview/llfloatergridstatus.h, newview/llfloatergroupinvite.cpp,
//   newview/llfloatergroupinvite.h, newview/llfloaterimnearbychathandler.cpp,
//   newview/llfloaterjoin.cpp, newview/llfloaterjoin.h,
//   newview/llfloatermarketplace.cpp, newview/llfloatermarketplace.h,
//   newview/llfloatermarketplacelistings.cpp,
//   newview/llfloatermarketplacelistings.h, newview/llfloaterperms.cpp,
//   newview/llfloaterperms.h, llui/llfloaterreg.cpp, llui/llfloaterreg.h,
//   newview/llfloaterreporter.cpp, newview/llfloaterreporter.h,
//   newview/llfloaterworldmap.cpp, newview/llfloaterworldmap.h,
//   newview/llgiveinventory.cpp, newview/llgiveinventory.h,
//   newview/llgroupactions.cpp, newview/llgroupactions.h,
//   newview/llgroupmgr.cpp, newview/llgroupmgr.h,
//   newview/llhudeffectlookat.cpp, newview/llhudeffectlookat.h,
//   newview/llhudobject.cpp, newview/llhudobject.h,
//   newview/llimprocessing.cpp, newview/llimview.cpp, newview/llimview.h,
//   newview/llinspectremoteobject.cpp, newview/llinspectremoteobject.h,
//   newview/llinventorybridge.cpp, newview/llinventorybridge.h,
//   newview/llinventorymodel.cpp, newview/llinventorymodel.h,
//   newview/llinventorypanel.cpp, newview/llinventorypanel.h,
//   llwindow/llkeyboard.cpp, llwindow/llkeyboard.h,
//   llwindow/llkeyboardmacosx.cpp, llwindow/llkeyboardmacosx.h,
//   llinventory/lllandmark.cpp, llinventory/lllandmark.h,
//   newview/lllandmarkactions.cpp, newview/lllandmarkactions.h,
//   newview/lllocationinputctrl.cpp, newview/lllocationinputctrl.h,
//   newview/lllogininstance.cpp, newview/lllogininstance.h,
//   newview/llmanipscale.cpp, newview/llmanipscale.h,
//   newview/llmarketplacefunctions.cpp, newview/llmarketplacefunctions.h,
//   newview/llmaterialeditor.cpp, newview/llmaterialeditor.h,
//   newview/llmediactrl.cpp, newview/llmediactrl.h,
//   llprimitive/llmediaentry.cpp, llprimitive/llmediaentry.h,
//   newview/llmoveview.cpp, newview/llmoveview.h, newview/llnavigationbar.cpp,
//   newview/llnavigationbar.h, newview/llnetmap.cpp, newview/llnetmap.h,
//   newview/llnotificationofferhandler.cpp, newview/llpanelgroupbulkban.cpp,
//   newview/llpanelgroupbulkban.h, newview/llpanelgroupexperiences.cpp,
//   newview/llpanelgroupexperiences.h, newview/llpanelgroupgeneral.cpp,
//   newview/llpanelgroupgeneral.h, newview/llpanelgroupinvite.cpp,
//   newview/llpanelgroupinvite.h, newview/llpanelgrouplandmoney.cpp,
//   newview/llpanelgrouplandmoney.h, newview/llpanelgrouproles.cpp,
//   newview/llpanelgrouproles.h, newview/llpanelland.cpp,
//   newview/llpanelland.h, newview/llpanelpresetspulldown.cpp,
//   newview/llpanelpresetspulldown.h, newview/llpanelprimmediacontrols.cpp,
//   newview/llpanelprimmediacontrols.h, newview/llpanelprofile.cpp,
//   newview/llpanelprofile.h, newview/llperfstats.cpp,
//   newview/llprogressview.cpp, newview/llprogressview.h,
//   newview/llselectmgr.cpp, newview/llselectmgr.h, newview/llslurl.cpp,
//   newview/llslurl.h, newview/llstartup.cpp, newview/llstartup.h,
//   newview/llteleporthistory.cpp, newview/llteleporthistory.h,
//   newview/llteleporthistorystorage.cpp, newview/llteleporthistorystorage.h,
//   llprimitive/lltextureentry.cpp, llprimitive/lltextureentry.h,
//   newview/lltool.cpp, newview/lltool.h, newview/lltoolbarview.cpp,
//   newview/lltoolbarview.h, newview/lltoolcomp.cpp, newview/lltoolface.cpp,
//   newview/lltoolface.h, newview/lltoolfocus.cpp, newview/lltoolgun.cpp,
//   newview/lltoolgun.h, newview/lltoolmgr.cpp, newview/lltoolmgr.h,
//   newview/lltoolobjpicker.cpp, newview/lltoolobjpicker.h,
//   newview/lltoolpie.cpp, newview/lltoolpie.h, newview/lltoolselect.cpp,
//   newview/lltoolselect.h, newview/lltracker.cpp, newview/lltracker.h,
//   llui/llui.cpp, llui/llui.h, newview/llurlfloaterdispatchhandler.cpp,
//   newview/llurlfloaterdispatchhandler.h, newview/llvieweraudio.cpp,
//   newview/llvieweraudio.h, newview/llviewercamera.cpp,
//   newview/llviewercamera.h, newview/llviewercontrol.cpp,
//   newview/llviewerdisplay.cpp, newview/llviewerdisplayname.cpp,
//   newview/llviewerdisplayname.h, newview/llviewerinput.cpp,
//   newview/llviewerinventory.cpp, newview/llviewerjoystick.cpp,
//   newview/llviewerjoystick.h, newview/llviewermedia.cpp,
//   newview/llviewermedia.h, newview/llviewermediafocus.cpp,
//   newview/llviewermediafocus.h, newview/llviewermenu.cpp,
//   newview/llviewermessage.cpp, newview/llviewerobject.cpp,
//   newview/llviewerobject.h, newview/llviewerparcelmedia.cpp,
//   newview/llviewerparcelmedia.h, newview/llviewerwindow.cpp,
//   newview/llviewerwindow.h, newview/llvoavatar.cpp, newview/llvoavatar.h,
//   newview/llvoavatarself.cpp, newview/llvoavatarself.h,
//   newview/llvoiceclient.cpp, newview/llvoiceclient.h,
//   newview/llvoicewebrtc.cpp, newview/llvoicewebrtc.h, newview/llweb.cpp,
//   newview/llweb.h, newview/llworldmapmessage.cpp,
//   newview/llworldmapmessage.h, newview/pipeline.cpp, newview/pipeline.h
//     Copyright (C) 2001-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/llpresetsmanager.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/fsfloaternearbychat.cpp, newview/fsfloaternearbychat.h,
//   newview/fsnearbychathub.cpp, newview/fsnearbychathub.h
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2012, Zi Ree @ Second Life
//     originally LGPL 2.1 only
//   newview/fsfloaterposer.cpp, newview/fsfloaterposer.h
//     Copyright (c) 2024 Angeldark Raymaker @ Second Life
//     originally LGPL 2.1 only
//   newview/fsfloaterposestand.cpp, newview/fsfloaterposestand.h
//     by Cinder Roxley
//     Beer-Ware Licence (Revision 42)
//   newview/fsfloatersearch.cpp, newview/fsfloatersearch.h
//     Copyright (C) 2012, Cinder Roxley
//     originally LGPL 2.1 only
//   newview/fsfloaterstreamtitle.cpp
//     Copyright (c) 2022 Ansariel Hiller @ Second Life
//     originally LGPL 2.1 only
//   newview/fsradarlistctrl.cpp
//     Copyright (c) 2011 Arrehn Oberlander
//     originally LGPL 2.1 only
//   newview/lfsimfeaturehandler.cpp, newview/lfsimfeaturehandler.h
//     Copyright (C) 2013 Liru Færs
//     originally LGPL 2.1 or later
//   newview/omnifilterengine.cpp, newview/omnifilterengine.h
//     Copyright (C) 2025, Zi Ree @ Second Life
//     originally LGPL 2.1 only
//   newview/piemenu.cpp, newview/piemenu.h
//     Copyright (C) 2010, Linden Research, Inc.
//     Copyright (C) 2011, Zi Ree @ Second Life
//     originally LGPL 2.1 only
//   newview/rlvactions.cpp, newview/rlvactions.h, newview/rlvcommon.cpp,
//   newview/rlvcommon.h, newview/rlvenvironment.cpp, newview/rlvenvironment.h
//     Copyright (c) 2009-2020, Kitty Barnett
//     originally LGPL 2.1
//   newview/rlvhandler.cpp, newview/rlvhandler.h
//     Copyright (c) 2009-2018, Kitty Barnett
//     originally LGPL 2.1
//   newview/rlvui.cpp, newview/rlvui.h
//     Copyright (c) 2009-2011, Kitty Barnett
//     originally LGPL 2.1
//   newview/streamtitledisplay.cpp
//     Copyright (c) 2010 Katharine Berry All rights reserved
//     Copyright (c) 2013 Cinder Roxley
//     3-clause BSD
//   newview/app_settings/key_bindings.xml,
//   newview/skins/default/xui/en/menu_login.xml,
//   newview/skins/default/xui/en/menu_viewer.xml,
//   newview/skins/default/xui/en/panel_preferences_move.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Own the viewer client. User actions enter through App::send_from.
//! Protocol traffic has a deliberately limited surface.
use super::*;
use aurora_net::{AgentControls, FetchResult, Fetcher, NetClient, NetStats};
use crossbeam_channel::Receiver;
use std::sync::Arc;

/// Borrow the existing queues. Cloning receivers would create competing consumers.
pub(super) struct Inbound<'a> {
    pub(super) events: &'a Receiver<(std::time::Instant, NetEvent)>,
    pub(super) results: &'a Receiver<FetchResult>,
}
pub(super) struct Transport {
    client: NetClient,
    pub(super) stats: Arc<NetStats>,
}

impl Transport {
    #[allow(clippy::disallowed_methods)]
    pub(super) fn new(mode: aurora_net::AssetConnections) -> Result<Self, aurora_net::NetError> {
        let client = NetClient::new(mode)?;
        Ok(Self {
            stats: client.stats.clone(),
            client,
        })
    }

    #[allow(clippy::disallowed_methods)]
    fn submit(&self, cmd: NetCommand) {
        self.client.send(cmd);
    }
    pub(super) fn login(&self, request: LoginRequest) {
        self.client.login(request);
    }
    pub(super) fn cancel_login(&self) {
        self.client.cancel_login();
    }
    pub(super) fn logout(&self) {
        self.submit(NetCommand::Logout);
    }
    pub(super) fn force_update(&self) {
        self.submit(NetCommand::ForceAgentUpdate);
    }
    pub(super) fn give_up_arrival(&self) {
        self.submit(NetCommand::ArrivalGivenUp);
    }
    pub(super) fn clear_object_cache(&self) {
        self.submit(NetCommand::ClearObjectCache);
    }
    pub(super) fn refuse_neighbours(&self, refuse: bool) {
        self.submit(NetCommand::RefuseNeighbourRegions(refuse));
    }
    pub(super) fn set_fov(&self, fov: f32) {
        self.submit(NetCommand::SetFov(fov));
    }
    // The logout flush must not create another pending acknowledgement.
    pub(super) fn resume_rights_grant(&self, friend: uuid::Uuid, rights: i32) {
        self.submit(NetCommand::GrantUserRights { friend, rights });
    }
    pub(super) fn inventory_known(&self, items: Vec<uuid::Uuid>, owner: uuid::Uuid) {
        self.submit(NetCommand::InventoryItemsKnown { items, owner });
    }
    pub(super) fn protocol_reply(&self, cmd: NetCommand) {
        if matches!(cmd, NetCommand::ChatReply { .. } | NetCommand::ImReply { .. }) {
            self.submit(cmd);
        }
    }
    pub(super) fn pose_consent(&self, cmd: NetCommand) {
        if matches!(
            cmd,
            NetCommand::BridgeQuery {
                query: aurora_net::bridge::query::Query::Pose { .. },
                ..
            }
        ) {
            self.submit(cmd);
        }
    }
    pub(super) fn script_report(&self, cmd: NetCommand) {
        if matches!(&cmd, NetCommand::Chat { channel, chat_type: aurora_net::ChatType::Whisper, message }
            if *channel != 0 && !message.is_empty())
        {
            self.submit(cmd);
        }
    }
    pub(super) fn controls(&self) -> AgentControls {
        *self.client.controls.lock()
    }
    pub(super) fn inbound(&self) -> Inbound<'_> {
        Inbound {
            events: &self.client.events,
            results: &self.client.fetch_results,
        }
    }
    pub(super) fn fetcher(&self) -> &Fetcher {
        &self.client.fetcher
    }
    pub(super) fn stream_inputs(&self) -> crate::scene::StreamInputs<'_> {
        crate::scene::StreamInputs {
            fetcher: self.fetcher(),
            runtime: self.runtime(),
            caps_http: self.caps_http(),
        }
    }
    pub(super) fn runtime(&self) -> &tokio::runtime::Handle {
        self.client.runtime()
    }
    pub(super) fn caps_http(&self) -> reqwest::Client {
        self.client.caps_http()
    }
    pub(super) fn wait_viewer_stats(&self, timeout: std::time::Duration) -> bool {
        self.client.wait_viewer_stats(timeout)
    }
    pub(super) fn set_viewer_stats(&self, side: aurora_net::viewer_stats::ViewerSide) {
        self.client.set_viewer_stats(side)
    }
    pub(super) fn set_seen_avatars(&self, avatars: Vec<aurora_net::render_info::SeenAvatar>) {
        self.client.set_seen_avatars(avatars)
    }
    pub(super) fn set_object_cache_dir(&self, dir: Option<std::path::PathBuf>) {
        self.client.set_object_cache_dir(dir)
    }
    pub(super) fn set_bandwidth(&self, kbps: f32) {
        self.client.set_bandwidth(kbps)
    }
    pub(super) fn set_asset_connections(&self, mode: aurora_net::AssetConnections) {
        self.client.set_asset_connections(mode)
    }
    pub(super) fn set_agent_language(&self, language: &str, public: bool) {
        self.client.set_agent_language(language, public)
    }
    pub(super) fn set_controls(&self, c: AgentControls) {
        self.client.set_controls(c)
    }
}
impl App {
    pub(super) fn send_from(&mut self, mut cmd: NetCommand, actor: uuid::Uuid) {
        // a link's original confirmed gone is not read again this session,
        // one given up after its attempts only after its pause
        // (`Inventory::drop_broken`): on a huge inventory, hundreds of dead
        // links each read over and over took requests from the folder walk.
        // Aurora's own rule: the Legacy Viewer's
        // LLViewerInventoryItem::getIsBrokenLink (llviewerinventory.cpp) is
        // only a state check and suppresses no read.
        if let NetCommand::FetchItems { items, .. } = &mut cmd {
            self.world.inventory.drop_broken(items);
            if items.is_empty() {
                return;
            }
        }
        if let NetCommand::SetAlwaysRun(run) = &mut cmd {
            *run &= !self.vr_walk_override.active();
        }
        // a region that does not bake: our own bakes stand for the server's
        if let NetCommand::RequestServerAppearance { cof_version } = cmd
            && self.world.bakes_locally()
        {
            self.local_bakes.refresh();
            self.world.apply(NetEvent::AppearanceRequestResult {
                cof_version,
                success: true,
                expected: None,
            });
            return;
        }
        self.settings.inventory.creation_permissions.prepare(&mut cmd);
        if !self.object_profile.retain_selection(&self.world, &mut cmd) {
            return;
        }
        if self.blender_live.local_command(&cmd, &self.world) {
            return;
        }
        self.rlva_sync_settings();
        if !self.rlva_switch.running() {
            self.named_teleport.cancel_scripts();
            self.world.maturity.cancel_script_teleports();
            if !actor.is_nil() {
                return;
            }
        }
        let outcome = self.world.rlva_send_boundary(&mut cmd, actor);
        // (the self-test reads the answer to the command it just sent)
        self.rlva_selftest.runner.boundary(outcome, &cmd);
        match outcome {
            crate::world::rlva::Boundary::Send => {}
            crate::world::rlva::Boundary::Dropped => return,
            crate::world::rlva::Boundary::Refused => {
                // (what a "restricted" notice stood for: the log names the
                // command, never its content)
                log::info!(
                    "rlva: {} refused at the send boundary (actor {actor})",
                    crate::world::rlva::command_name(&cmd)
                );
                let blocked = aurora_i18n::tr!("rlva-blocked");
                // the watchdog's own commands say nothing to the user, but
                // whoever waits for their answer still gets it
                if crate::world::rlva::refusal_shown(actor) {
                    self.world.system_notice(blocked, crate::world::notice_topics::Topic::Warning);
                }
                // answered at once, as the demo answers a change it applies
                if let Some(reply) = crate::world::rlva::refused_reply(&cmd, blocked) {
                    self.on_app_event(reply);
                }
                return;
            }
        }
        // one grant of rights in flight per friend (world/friend_rights.rs):
        // a newer choice waits for the server's answer to the one sent
        if let NetCommand::GrantUserRights { friend, rights } = cmd
            && !self.world.social.rights_sync.send(friend, rights, Instant::now())
        {
            return;
        }
        if let NetCommand::PickInfoRequest { creator, pick } = &cmd {
            use crate::world::profiles::PickRead;
            match self.world.profiles.pick_read(*creator, *pick, Instant::now()) {
                PickRead::Wait => return,
                // The synthetic simulator withholds exactly the first reply
                // after each explicit move. The user's Retry gets the real fixture.
                PickRead::FirstAfterMove if self.demo && crate::demo::slow_pick_reply() => return,
                _ => {}
            }
        }
        if self.demo
            && let NetCommand::SetAlwaysRun(run) = cmd
        {
            log::info!("demo: SetAlwaysRun({run}) sent");
        }
        if let NetCommand::GroupTitleUpdate { group, role } = &cmd {
            self.world.group_data.title_sent(*group, *role);
            self.world.region_titles.title_sent(*group, *role);
        }
        if let NetCommand::Build(aurora_net::build::BuildCmd::Transform { handle, updates }) = &cmd {
            self.world.objects.note_sent_transforms(*handle, updates, Instant::now());
        }
        self.world.rlva_note_sent(&mut cmd, actor, Instant::now());
        self.world.rlva_filter_lure(&mut cmd);
        let cmd = if let NetCommand::Chat {
            message,
            channel,
            chat_type,
        } = cmd
        {
            let mut outgoing = self.world.rlva.outgoing_chat(&message, channel, chat_type).into_iter();
            let Some(first) = outgoing.next() else {
                return;
            };
            for command in outgoing {
                self.net.submit(command);
            }
            first
        } else {
            cmd
        };
        if let Some(flags) = self.native_anchor.observe(&cmd, self.world.agent.seated, Instant::now()) {
            let release = self.native_anchor.command(flags);
            self.send(release);
        }
        if self.bridge_runtime.observe_command(&cmd, Instant::now()) {
            let prefs = self.settings.bridge.entry(self.world.agent_id).or_default();
            if prefs.mode == crate::world::bridge::LockMode::Bridge {
                prefs.enabled = false;
                if !self.demo {
                    self.settings.save();
                }
            }
        }
        if self.demo && (self.rlva_selftest_demo_command(&cmd) || self.bridge_demo_command(&cmd)) {
            return;
        }
        // AURORA_DEMO_TELEPORT_FAILED: the region refuses every teleport, an
        // accepted lure included (a link to another region is refused in
        // teleport_to_location_looking)
        if self.demo
            && matches!(
                cmd,
                NetCommand::TeleportTo { .. }
                    | NetCommand::TeleportLandmark(_)
                    | NetCommand::TeleportToRegion { .. }
                    | NetCommand::TeleportHome
                    | NetCommand::AcceptLure { .. }
            )
            && self.demo_teleport_refused()
        {
            return;
        }
        // LLAgent::startTeleportRequest: a teleport waits while the maturity
        // preference is not in sync with the server (TELEPORT_PENDING)
        self.named_teleport.observe(&cmd, actor);
        if !self.world.maturity.synced()
            && matches!(
                cmd,
                NetCommand::TeleportTo { .. }
                    | NetCommand::TeleportLandmark(_)
                    | NetCommand::TeleportToRegion { .. }
                    | NetCommand::TeleportHome
                    | NetCommand::AcceptLure { .. }
            )
        {
            log::info!("teleport: waiting for the maturity preference");
            self.world.maturity.hold(cmd, actor);
            return;
        }
        // LLAgent::mTeleportRequest: what a refusal for the rating restarts
        if matches!(
            cmd,
            NetCommand::TeleportTo { .. }
                | NetCommand::TeleportLandmark(_)
                | NetCommand::TeleportToRegion { .. }
                | NetCommand::TeleportHome
                | NetCommand::AcceptLure { .. }
        ) {
            let show_progress = self.world.tp_show_progress;
            self.world.teleport_access.sent(&cmd, actor, self.tp_dest.clone(), show_progress);
        }
        // AURORA_DEMO_EXPERIENCE: the simulator and the capabilities
        if self.demo
            && let Some(reply) = self.experience_demo.as_mut().and_then(|demo| demo.reply(&cmd))
        {
            self.apply_experience_demo(reply);
            return;
        }
        // AURORA_DEMO_HOME / AURORA_DEMO_USERINFO: the region's answers
        if self.demo
            && let NetCommand::SetHomeLocation { position, .. } = cmd
        {
            for ev in crate::demo::home::reply(position) {
                self.world.apply(ev);
            }
            return;
        }
        if self.demo
            && let Some(events) = crate::demo::home::user_info_reply(&cmd)
        {
            for ev in events {
                self.world.apply(ev);
            }
            return;
        }
        // AURORA_DEMO_SIM_CONSOLE / AURORA_DEMO_VOICE_MODERATION: the
        // region's answers
        if self.demo
            && let NetCommand::SimConsole(command) = &cmd
        {
            self.world.apply(crate::demo::sim_extras::console_reply(command));
            return;
        }
        if self.demo
            && let NetCommand::ModerateVoice { target, mute } = cmd
        {
            let peers: Vec<uuid::Uuid> = self.world.calls.voice_peers.iter().copied().collect();
            crate::demo::sim_extras::moderate(target, mute, &peers);
            return;
        }
        // AURORA_DEMO_MATURITY: the server agrees, keeps its value or fails
        if self.demo
            && let NetCommand::SetMaturityPreference(maturity) = cmd
        {
            let result = crate::demo::maturity_reply(maturity);
            log::info!("demo maturity: asked {maturity}, answer {result:?}");
            self.world.apply(NetEvent::MaturityPreference(result));
            return;
        }
        // AURORA_DEMO_TELEPORT_ACCESS: the adult neighbour refuses the
        // preference (TeleportFailed with its AlertInfo)
        if self.demo {
            let away = match &cmd {
                NetCommand::TeleportTo { handle, .. } => Some(*handle) != self.world.main_region,
                NetCommand::AcceptLure { .. } => true,
                _ => false,
            };
            if away && let Some(blocked) = crate::demo::teleport_access_refusal(self.world.agent_access().preferred) {
                log::info!("demo teleport refused for its rating: {}", blocked.code);
                let code = blocked.code.clone();
                self.world.apply(NetEvent::TeleportAccessBlocked(blocked));
                // the prompt replaces the simulator's reason and its popup
                self.world.apply(NetEvent::TeleportFailed {
                    reason: String::new(),
                    code: Some(code),
                    region: String::new(),
                });
                return;
            }
        }
        if self.demo && self.gesture_demo_command(&cmd) {
            return;
        }
        // the demo server applies a grant of rights and answers it a little
        // later, as the grid does (AURORA_DEMO_RIGHTS_DELAY_MS)
        if self.demo && matches!(cmd, NetCommand::GrantUserRights { .. }) {
            match crate::demo::rights_answer_delay() {
                Some(delay) => {
                    log::info!("demo rights: {cmd:?} answered in {delay:?}");
                    self.demo_lookups.push((Instant::now() + delay, cmd));
                }
                None => log::info!("demo rights: {cmd:?} left without an answer"),
            }
            return;
        }
        // AURORA_DEMO_SLURLS: a region lookup answered a little later
        if self.demo && crate::demo::slurls_scene() && matches!(cmd, NetCommand::MapNameRequest { .. }) {
            self.demo_lookups.push((Instant::now() + crate::demo::SLURLS_LOOKUP_DELAY, cmd));
            return;
        }
        if self.demo
            && let NetCommand::SetHoverHeight { region, request, value } = &cmd
        {
            let success = !std::env::var("AURORA_DEMO_HOVER_HEIGHT").is_ok_and(|mode| mode == "failure");
            log::info!("demo hover height: committed {value:.3}, success {success}");
            self.world.hover_height.reply(*request, *region, success);
            return;
        }
        if self.demo
            && let NetCommand::UploadAsset { request, upload } = cmd
        {
            self.demo_asset_upload(request, upload);
            return;
        }
        if self.demo {
            if self.demo_inventory_offer(&cmd) {
                return;
            }
            if let Some(demo) = &mut self.outfit_restore_demo
                && demo.handle(&cmd, &mut self.world, Instant::now())
            {
                return;
            }
            if let NetCommand::QuoteMesh { request, .. } = &cmd {
                // `bulk-mesh-refused`: the first price asked is refused
                let refused =
                    self.imports.demo_mode == "bulk-mesh-refused" && !std::mem::replace(&mut self.imports.demo_price_refused, true);
                self.on_app_event(NetEvent::MeshQuoted {
                    request: *request,
                    result: if self.imports.demo_mode == "bulk-mesh-denied" {
                        Err(aurora_net::inventory::upload::Error::MeshPermission)
                    } else if refused {
                        Err(aurora_net::inventory::upload::Error::Refused(
                            aurora_net::inventory::upload::Rejection {
                                status: Some(500),
                                identifier: String::new(),
                                messages: Vec::new(),
                            },
                        ))
                    } else {
                        Ok(aurora_net::inventory::mesh_upload::Quote {
                            token: uuid::Uuid::new_v4(),
                            cost: 11,
                            data: aurora_llsd::Llsd::new_map(),
                        })
                    },
                });
                return;
            }
            if let NetCommand::UploadMesh { request, .. } = &cmd {
                if let Some(upload) = self.imports.demo_mesh_request() {
                    self.demo_asset_upload(*request, upload);
                }
                return;
            }
            match &cmd {
                NetCommand::Build(aurora_net::build::BuildCmd::SetTextures { local_id, .. })
                    if ui::color_picker::demo::mode().is_some() =>
                {
                    log::info!("demo color ObjectImage: prim={local_id}");
                }
                NetCommand::TeleportTo { handle, position, look_at } => {
                    if Some(*handle) == self.world.main_region {
                        self.demo_unseat_on_teleport();
                        self.world.apply(NetEvent::TeleportLocal {
                            flying: self.world.agent.flying
                                || (crate::demo::friend_join_flight_scenario()
                                    && !crate::demo::friend_join_late_flight_scenario()
                                    && !crate::demo::friend_join_custom_flight_scenario()),
                        });
                        if let Some(ev) = self.world.apply(NetEvent::AgentMovementComplete {
                            handle: *handle,
                            position: *position,
                            look_at: *look_at,
                        }) {
                            self.on_app_event(ev);
                        }
                    } else {
                        aurora_net::transition::begin(
                            aurora_net::transition::Kind::Teleport,
                            || "demo teleport started (offline: no simulator)".to_string(),
                            &self.net.stats,
                        );
                        self.demo_tp_start = Some(Instant::now());
                        self.demo_tp_dest = Some(*position);
                        self.demo_tp_region = crate::demo::friend_join_scenario().then_some(*handle);
                    }
                }
                NetCommand::ObjectGrab { local_id, surface, .. } => {
                    log::info!("demo touch_start: prim={local_id}, face={}, uv={:?}", surface.face, surface.uv);
                    self.world.system_message(aurora_i18n::tr!("app-demo-touch-start-simulated"));
                }
                NetCommand::ObjectGrabUpdate { surface, .. } => {
                    log::info!(
                        "demo touch / grab update: face={}, uv={:?}, st={:?}",
                        surface.face,
                        surface.uv,
                        surface.st
                    );
                }
                NetCommand::ObjectRelease { local_id, surface, .. } => {
                    log::info!("demo touch_end: prim={local_id}, face={}", surface.face);
                    self.world.system_message(aurora_i18n::tr!("app-demo-touch-end-simulated"));
                }
                NetCommand::AvatarTexturesRequest(id) => log::info!("demo avatartexturesrequest: {id}"),
                NetCommand::IncrementCofVersion => {
                    // the server's answer: the folder's version, one step on
                    let version = self
                        .world
                        .inventory
                        .folders
                        .values()
                        .find(|f| f.info.type_default == crate::world::outfit::FT_CURRENT_OUTFIT && !f.library)
                        .map(|f| f.info.version + 1);
                    log::info!("demo IncrementCOFVersion: {version:?}");
                    let _ = self.world.apply(NetEvent::CofVersionIncremented(version));
                }
                _ => {}
            }
            let expense = match &cmd {
                NetCommand::BuyObject { price, .. } => Some((*price, "achat")),
                NetCommand::PayObject { amount, .. } | NetCommand::PayResident { amount, .. } => Some((*amount, "paiement")),
                _ => None,
            };
            if let Some((amount, kind)) = expense {
                log::info!("demo action: {kind} L$ {amount}");
                let balance = self.world.balance.unwrap_or(250).saturating_sub(amount);
                self.world.apply(NetEvent::Balance(balance));
                self.pay_ui.on_balance(balance);
                self.world.system_message(aurora_i18n::tr!(
                    "app-demo-of-l-simulated",
                    kind = kind.to_string(),
                    amount = format!("{}", amount)
                ));
            }
            // the simulator's MoneyBalanceReply names a gift (the money
            // tracker, the card in the payee's conversation)
            if let NetCommand::PayResident {
                to,
                group,
                amount,
                message,
            } = &cmd
            {
                let item = if message.is_empty() { "Payment" } else { message.as_str() };
                let reply = NetEvent::MoneyTransaction {
                    id: uuid::Uuid::new_v4(),
                    success: true,
                    kind: 5001,
                    source: self.world.agent_id,
                    source_group: false,
                    dest: *to,
                    dest_group: *group,
                    amount: *amount,
                    item: item.to_owned(),
                    description: String::new(),
                };
                self.record_money(&reply);
                self.world.payment(&reply);
            }
            // a sit on any prim, and the stand up from it (app/own_motion.rs);
            // the stand up's animations still come from demo::respond
            let seated_on_demo_prim = self.demo_seat.is_some();
            if self.demo_sit_command(&cmd) && matches!(cmd, NetCommand::RequestSit { .. }) {
                return;
            }
            if matches!(&cmd, NetCommand::OneShotControl(f) if f & control::STAND_UP != 0)
                && !seated_on_demo_prim
                && std::env::var_os("AURORA_DEMO_ACTIONS").is_some()
            {
                self.world.apply(NetEvent::ObjectUpdates {
                    handle: self.world.main_region.unwrap_or_default(),
                    objects: vec![crate::demo::action_avatar(false)],
                });
            }
            if let NetCommand::RequestObjects { handle, local_ids } = &cmd {
                let objects = local_ids
                    .iter()
                    .filter_map(|local_id| {
                        self.world
                            .objects
                            .index_of(&crate::world::objects::ObjKey {
                                region: *handle,
                                local_id: *local_id,
                            })
                            .and_then(|i| self.world.objects.get(i))
                            .map(crate::build::replace::demo_update)
                    })
                    .collect();
                self.world.apply(NetEvent::ObjectUpdates { handle: *handle, objects });
                return;
            }
            if let NetCommand::Build(b) = &cmd {
                for ev in self.build_demo.reply(&self.world, b) {
                    if let Some(e) = self.world.apply(ev) {
                        self.on_app_event(e);
                    }
                }
                return;
            }
            if self.demo_script_command(&cmd)
                || self.demo_currency_command(&cmd)
                || self.demo_buy_land_command(&cmd)
                || self.demo_marketplace_command(&cmd)
            {
                return;
            }
            if matches!(cmd, NetCommand::RequestInventoryMerchant) {
                self.inventory_ui.merchant = true;
                return;
            }
            if let NetCommand::EditInventory { request, change } = &cmd {
                let result = crate::world::inventory::actions::demo_mutate(&mut self.world.inventory, self.world.agent_id, change.clone());
                self.on_app_event(NetEvent::InventoryEdited { request: *request, result });
                return;
            }
            if crate::world::received_items::demo_accept(&mut self.world, &cmd) {
                return;
            }
            if let Some(ev) = crate::demo::task_offer_delivery(&cmd, self.world.agent_id) {
                if let Some(e) = self.world.apply(ev) {
                    self.on_app_event(e);
                }
                return;
            }
            if let NetCommand::UploadInventoryThumbnail {
                request,
                item,
                folder,
                parent,
                data,
            } = &cmd
            {
                let asset = uuid::Uuid::new_v4();
                if let Ok(decoded) = aurora_assets::decode_j2k(data, 0) {
                    let texture = self.egui_ctx.load_texture(
                        format!("demo_thumbnail_{asset}"),
                        egui::ColorImage::from_rgba_unmultiplied([decoded.width as usize, decoded.height as usize], &decoded.data),
                        egui::TextureOptions::LINEAR,
                    );
                    self.ui_images.insert(asset, texture);
                }
                let change = aurora_net::inventory::thumbnail::patch(*item, *folder, *parent, asset);
                let result = crate::world::inventory::actions::demo_mutate(&mut self.world.inventory, self.world.agent_id, change);
                self.on_app_event(NetEvent::InventoryEdited { request: *request, result });
                return;
            }
            if let NetCommand::CopyInventoryItems(copies) = &cmd {
                let items = copies
                    .iter()
                    .filter_map(|c| {
                        self.world.inventory.items.get(&c.item).cloned().map(|mut it| {
                            it.id = uuid::Uuid::new_v4();
                            it.parent = c.parent;
                            it
                        })
                    })
                    .collect();
                self.world.inventory.add_items(items);
                return;
            }
            // the server's copy: the default folder of its type for a nil parent
            if let NetCommand::CopyInventoryItem { request, copy } = &cmd {
                let inv = &self.world.inventory;
                let result = inv
                    .items
                    .get(&copy.item)
                    .cloned()
                    .map(|mut it| {
                        it.id = uuid::Uuid::new_v4();
                        it.owner = self.world.agent_id;
                        if !copy.name.is_empty() {
                            it.name.clone_from(&copy.name);
                        }
                        it.parent = if copy.parent.is_nil() {
                            crate::world::inventory::actions::system(inv, it.asset_type).unwrap_or(inv.root)
                        } else {
                            copy.parent
                        };
                        it
                    })
                    .ok_or_else(|| aurora_i18n::tr!("inventory-copy-unconfirmed").into());
                if let Ok(it) = &result {
                    self.world.inventory.add_items(vec![it.clone()]);
                }
                self.on_app_event(NetEvent::InventoryItemCopied { request: *request, result });
                return;
            }
            if let NetCommand::FinishInventoryCopies { request, reply } = &cmd {
                let items = reply
                    .copies
                    .iter()
                    .filter_map(|c| {
                        self.world.inventory.items.get(&c.item).cloned().map(|mut it| {
                            it.id = uuid::Uuid::new_v4();
                            it.parent = c.parent;
                            it
                        })
                    })
                    .collect();
                self.world.inventory.add_items(items);
                let change = aurora_net::inventory::operations::Mutation {
                    refresh: reply.refresh.clone(),
                    ..Default::default()
                };
                let result = crate::world::inventory::actions::demo_mutate(&mut self.world.inventory, self.world.agent_id, change).map(
                    |mut completed| {
                        completed.created.clone_from(&reply.created);
                        completed
                    },
                );
                self.on_app_event(NetEvent::InventoryEdited { request: *request, result });
                return;
            }
            if let NetCommand::CreateInventoryWearable {
                parent,
                kind,
                name,
                permissions,
                ..
            } = &cmd
            {
                self.send(NetCommand::CreateInventoryItem {
                    parent: *parent,
                    kind: aurora_net::inventory::operations::NewItem::Wearable(*kind),
                    name: name.clone(),
                    permissions: *permissions,
                });
                return;
            }
            if let NetCommand::CreateNotecardItem {
                request,
                parent,
                name,
                data,
                permissions,
            } = &cmd
            {
                let item = aurora_net::inventory::InvItem {
                    id: uuid::Uuid::new_v4(),
                    parent: *parent,
                    name: name.clone(),
                    asset_type: 7,
                    inv_type: 7,
                    asset_id: uuid::Uuid::new_v4(),
                    owner: self.world.agent_id,
                    creator: self.world.agent_id,
                    base_mask: 0x7fff_ffff,
                    owner_mask: 0x7fff_ffff,
                    next_owner_mask: permissions.unwrap_or_default().next_owner,
                    group_mask: permissions.unwrap_or_default().group,
                    everyone_mask: permissions.unwrap_or_default().everyone,
                    ..Default::default()
                };
                self.demo_documents.insert(item.id, data.clone());
                self.world.inventory.add_items(vec![item.clone()]);
                self.on_app_event(NetEvent::InventoryContentSaved {
                    request: *request,
                    item: item.id,
                    result: Ok(item),
                });
                return;
            }
            if let NetCommand::SaveInventoryContent { request, item, data, .. } = &cmd {
                if std::env::var("AURORA_DEMO_INVENTORY").is_ok_and(|v| v == "note-error") {
                    self.on_app_event(NetEvent::InventoryContentSaved {
                        request: *request,
                        item: *item,
                        result: Err(aurora_i18n::tr!("notecard-demo-save-error").into()),
                    });
                    return;
                }
                let result = self
                    .world
                    .inventory
                    .items
                    .get(item)
                    .cloned()
                    .map(|mut it| {
                        it.asset_id = uuid::Uuid::new_v4();
                        self.demo_documents.insert(it.id, data.clone());
                        it
                    })
                    .ok_or_else(|| aurora_i18n::tr!("common-item-not-found").to_owned());
                // a saved settings item's new asset, as the simulator would serve it
                if let Ok(it) = &result
                    && it.asset_type == 56
                    && let Some(map) = crate::world::eep::Settings::decode_asset(data)
                    && let Some(s) = crate::world::eep::Settings::from_llsd(&map)
                {
                    self.scene.settings.insert_local(it.asset_id, s, Some(map));
                }
                self.on_app_event(NetEvent::InventoryContentSaved {
                    request: *request,
                    item: *item,
                    result,
                });
                return;
            }
            if let NetCommand::CreateSettingsItem {
                request,
                parent,
                name,
                subtype,
                next_owner_mask,
                data,
            } = &cmd
            {
                let item = aurora_net::inventory::InvItem {
                    id: uuid::Uuid::new_v4(),
                    parent: *parent,
                    name: name.clone(),
                    asset_type: 56,
                    inv_type: 25,
                    asset_id: uuid::Uuid::new_v4(),
                    flags: u32::from(*subtype),
                    owner: self.world.agent_id,
                    creator: self.world.agent_id,
                    base_mask: 0x7fffffff,
                    owner_mask: 0x7fffffff,
                    everyone_mask: 0x8000,
                    next_owner_mask: next_owner_mask.unwrap_or(0x86000),
                    ..Default::default()
                };
                self.demo_documents.insert(item.id, data.clone());
                if let Some(map) = crate::world::eep::Settings::decode_asset(data)
                    && let Some(s) = crate::world::eep::Settings::from_llsd(&map)
                {
                    self.scene.settings.insert_local(item.asset_id, s, Some(map));
                }
                self.world.inventory.add_items(vec![item.clone()]);
                self.on_app_event(NetEvent::InventoryContentSaved {
                    request: *request,
                    item: item.id,
                    result: Ok(item),
                });
                return;
            }
            if let NetCommand::CopyNotecardInventory {
                editor,
                notecard,
                item,
                open,
                ..
            } = &cmd
            {
                let mut copied = item.as_ref().clone();
                copied.id = uuid::Uuid::new_v4();
                copied.parent =
                    crate::world::inventory::actions::system(&self.world.inventory, copied.asset_type).unwrap_or(self.world.inventory.root);
                copied.owner = self.world.agent_id;
                self.notecard_inventory_copied(*editor, *notecard, *open, Ok(copied));
                return;
            }
            if let NetCommand::PreviewTaskNotecard { object, item, .. } = &cmd {
                let data = self.demo_documents.get(&item.id).cloned().unwrap_or_else(|| {
                    crate::world::inventory::demo::note_asset(
                        std::env::var("AURORA_DEMO_INVENTORY").is_ok_and(|v| v == "note-task-embedded"),
                    )
                });
                self.task_notecard_preview(*object, item.id, item.asset_id, Ok(data));
                return;
            }
            if let NetCommand::SaveTaskNotecard {
                request,
                object,
                item,
                data,
                ..
            } = &cmd
            {
                let result = if std::env::var("AURORA_DEMO_INVENTORY").is_ok_and(|v| v == "note-task-error") {
                    Err(aurora_i18n::tr!("notecard-demo-save-error").into())
                } else {
                    self.demo_documents.insert(*item, data.clone());
                    Ok(uuid::Uuid::new_v4())
                };
                self.task_notecard_saved(*request, *object, *item, result);
                return;
            }
            if let NetCommand::CreateScriptItem {
                request,
                parent,
                name,
                description,
                source,
            } = &cmd
            {
                self.demo_create_script(*request, *parent, name, description, source);
                return;
            }
            if let NetCommand::CreateInventoryItem {
                parent,
                kind,
                name,
                permissions,
            } = &cmd
            {
                let (asset, inventory, subtype) = kind.types();
                // a landmark's asset is written by the server from where the
                // agent stands (the demo region has no id: a version 1
                // landmark, with the global position)
                let asset_id = match (kind, self.world.agent_global()) {
                    (aurora_net::inventory::operations::NewItem::Landmark, Some(g)) => {
                        let id = uuid::Uuid::new_v4();
                        let text = format!("Landmark version 1\nposition {} {} {}\n", g.x, g.y, g.z);
                        self.world.landmarks.on_data(id, Some(text.as_bytes()));
                        id
                    }
                    _ => uuid::Uuid::nil(),
                };
                let item = aurora_net::inventory::InvItem {
                    asset_id,
                    id: uuid::Uuid::new_v4(),
                    parent: *parent,
                    name: name.clone(),
                    asset_type: asset as i32,
                    inv_type: inventory as i32,
                    flags: subtype as u32,
                    owner: self.world.agent_id,
                    creator: self.world.agent_id,
                    base_mask: 0x7fffffff,
                    owner_mask: 0x7fffffff,
                    next_owner_mask: permissions.map_or(0x7fff_ffff, |p| p.next_owner),
                    group_mask: permissions.map_or(0, |p| p.group),
                    everyone_mask: permissions.map_or(0, |p| p.everyone),
                    // the server dates every item it creates: the Recent
                    // tab leaves out an undated one (#5891)
                    created_at: crate::ui::inventory::view::now(),
                    ..Default::default()
                };
                self.on_app_event(NetEvent::InventoryCreated(item));
                return;
            }
            if let NetCommand::PreviewInventoryItem(it) = &cmd {
                let library = (it.asset_type == 56).then(|| crate::demo::env::asset_bytes(it.asset_id)).flatten();
                let bytes = self.demo_documents.get(&it.id).cloned().or(library).unwrap_or_else(|| match it.asset_type {
                    56 => b"<?llsd/notation?>\n{'type':'sky'}".to_vec(),
                    57 => aurora_llsd::to_binary(
                        &aurora_llsd::llsd_map! { "version" => "1.1", "type" => "GLTF 2.0", "data" => "{\"asset\":{\"version\":\"2.0\"},\"materials\":[{}]}" },
                    ),
                    7 => crate::world::inventory::demo::note_asset(
                        std::env::var("AURORA_DEMO_INVENTORY").is_ok_and(|v| matches!(v.as_str(), "note-embedded" | "note-image" | "note-landmark" | "note-copy" | "note-menu-right" | "note-rez")),
                    ),
                    _ => aurora_i18n::tr!("app-demo-content", value0 = it.name.to_string()).into_bytes(),
                });
                let result = Ok(bytes);
                self.toolbar_notecard_preview(it.id, it.asset_id, &result);
                self.inventory_preview(it.id, it.asset_id, result);
                return;
            }
            if let NetCommand::UpdateOutfit { request, change } = &cmd {
                let result = crate::world::appearance::demo_mutate(&mut self.world.inventory, self.world.agent_id, change);
                self.on_app_event(NetEvent::OutfitUpdated { request: *request, result });
                return;
            }
            if let NetCommand::SetInventoryFavorite { item, favorite } = &cmd {
                let result = self
                    .world
                    .inventory
                    .items
                    .get(item)
                    .cloned()
                    .map(|mut it| {
                        it.favorite = *favorite;
                        it
                    })
                    .ok_or_else(|| aurora_i18n::tr!("common-item-not-found").into());
                self.on_app_event(NetEvent::InventoryFavoriteUpdated { item: *item, result });
                return;
            }
            if let NetCommand::UpdateOutfitCategory { request, change } = &cmd {
                let result = crate::world::appearance::demo_category(&mut self.world.inventory, self.world.agent_id, change);
                self.on_app_event(NetEvent::OutfitUpdated { request: *request, result });
                return;
            }
            // the demo backpack comes back with its prims; other outfit
            // objects are invisible placeholders
            if let NetCommand::RezAttachments(items) = &cmd {
                // the simulator refuses a coalesced object, with its own
                // English alert (CantAttackMultipleObjOneSpot)
                let (refused, items): (Vec<_>, Vec<_>) = items.iter().partition(|item| {
                    self.world
                        .inventory
                        .items
                        .get(&item.item_id)
                        .is_some_and(crate::world::appearance::coalesced)
                });
                for _ in refused {
                    self.world.apply(NetEvent::Alert {
                        message: "You can't attach multiple objects to one spot.".into(),
                    });
                }
                self.world.apply(NetEvent::ObjectUpdates {
                    handle: self.world.main_region.unwrap_or_default(),
                    objects: items
                        .into_iter()
                        .flat_map(|item| crate::demo::worn::rez(item).unwrap_or_else(|| vec![crate::demo::outfit_attachment(item)]))
                        .collect(),
                });
                return;
            }
            // DetachAttachmentIntoInv names the item: the simulator kills the
            // object worn from it, whatever its object id
            if let NetCommand::DetachAttachments(items) = &cmd {
                let local_ids = items
                    .iter()
                    .filter_map(|id| self.world.worn_attachment(id))
                    .filter_map(|idx| self.world.objects.get(idx))
                    .map(|o| o.key.local_id)
                    .collect();
                self.world.apply(NetEvent::ObjectsKilled {
                    handle: self.world.main_region.unwrap_or_default(),
                    local_ids,
                });
                return;
            }
            // ObjectDetach of a temporary attachment: there is no item to
            // keep, the simulator kills the object
            if let NetCommand::DetachObject { handle, local_id } = &cmd {
                self.world.apply(NetEvent::ObjectsKilled {
                    handle: *handle,
                    local_ids: vec![*local_id],
                });
                return;
            }
            // the sample offer of the notification center is "already in the
            // inventory", like a resident's offer on the grid
            if let NetCommand::FetchItems { items, owner } = &cmd
                && items.contains(&crate::demo::DEMO_OFFER)
            {
                let parent = crate::world::inventory::actions::system(&self.world.inventory, 6).unwrap_or(self.world.inventory.root);
                self.world.inventory.add_items(vec![crate::demo::offered_item(parent, *owner)]);
                return;
            }
            // the demo's dataserver creates the group and takes its fee from
            // the balance, or refuses it (name taken, L$ or group limit)
            if let NetCommand::CreateGroup { name, info } = &cmd {
                let fee = ui::group_profile::create::fee(&self.world);
                let can_join = ui::group_profile::create::can_join_groups(&self.world);
                let balance = self.world.balance.unwrap_or(250);
                for ev in crate::demo::group::create(name, info, balance, fee, can_join) {
                    if let Some(e) = self.world.apply(ev) {
                        self.on_app_event(e);
                    }
                }
                return;
            }
            // a new classified is paid when it is published, as the
            // simulator does on the grid
            if let Some(price) = crate::demo::classifieds::price_of_new(&cmd)
                && let Some(balance) = self.world.balance
            {
                self.world.apply(NetEvent::Balance(balance - price));
            }
            let mut events = match self.demo_fetch.as_ref() {
                Some(source) => crate::world::inventory::demo::fetch_reply(&cmd, &self.world.inventory, source, &mut self.demo_faults)
                    .unwrap_or_else(|| crate::demo::demo_reply(&cmd)),
                None => crate::demo::demo_reply(&cmd),
            };
            if matches!(
                cmd,
                NetCommand::Call {
                    method: aurora_net::CallMethod::StartConference { .. },
                    ..
                }
            ) && crate::demo::calls::mode() == Some(crate::demo::calls::Mode::ConferenceFocus)
            {
                self.call_demo.delay_conference_start(&mut events, Instant::now());
            }
            for mut ev in events {
                crate::demo::saved_profile_picks(&self.world.profiles, self.world.agent_id, &mut ev);
                crate::ao::demo::preserve_custom_motions(&self.world, &cmd, &mut ev);
                if matches!(cmd, NetCommand::ObjectRelease { .. }) {
                    crate::demo::hud::preserve_touch_transform(&self.world, &mut ev);
                }
                if let NetEvent::InventoryContents(contents) | NetEvent::InventoryTreeFetched { result: Ok(contents), .. } = &mut ev {
                    for c in contents {
                        // the synthetic listing of its folder keeps the offered item
                        if let Some(offer) = self.world.inventory.items.get(&crate::demo::DEMO_OFFER)
                            && offer.parent == c.folder_id
                            && c.items.iter().all(|it| it.id != offer.id)
                        {
                            c.items.push(offer.clone());
                        }
                        crate::world::inventory::demo::keep_live_listing(&self.world.inventory, c);
                    }
                }
                if let Some(e) = self.world.apply(ev) {
                    self.on_app_event(e);
                }
            }
            return;
        }
        let mut cmd = cmd;
        self.world.prepare_inventory_command(&mut cmd);
        // (nor an item already on its way: one read an item at a time,
        // claimed only as it is really sent)
        let attachment = matches!(cmd, NetCommand::FetchAttachmentItems { .. });
        if let NetCommand::FetchItems { items, .. } | NetCommand::FetchAttachmentItems { items } = &mut cmd {
            self.world.inventory.claim_item_reads(items, attachment, std::time::Instant::now());
            if items.is_empty() {
                return;
            }
        }
        self.net.submit(cmd);
    }
}

#[cfg(test)]
mod tests {
    use super::{FetchResult, Inbound, NetEvent};
    use std::path::Path;

    #[test]
    fn rlva_transport_preserves_independent_fifos() {
        let (tx, events) = crossbeam_channel::unbounded();
        let (assets, results) = crossbeam_channel::unbounded();
        let input = Inbound {
            events: &events,
            results: &results,
        };
        let now = std::time::Instant::now();
        for value in [4u8, 1, 7] {
            tx.send((now, NetEvent::GodLevel(value))).unwrap();
            assets
                .send(FetchResult {
                    key: u64::from(value),
                    status: 200,
                    complete: true,
                    offset: 0,
                    total: None,
                    data: Ok(vec![value]),
                    cancelled: false,
                })
                .unwrap();
        }
        for expected in [4u8, 1, 7] {
            assert!(matches!(input.events.try_recv(),Ok((stamp,NetEvent::GodLevel(level))) if stamp==now && level==expected));
        }
        assert!(events.is_empty());
        assert_eq!(input.results.try_iter().map(|r| r.key).collect::<Vec<_>>(), [4, 1, 7]);
        assert!(results.is_empty());
    }

    // Review inventory. Clippy resolves aliases and function references.
    fn raw_access(source: &str) -> bool {
        let text: String = source.split_whitespace().collect();
        [
            "NetClient",
            ".net.send(",
            "allow(clippy::disallowed_methods",
            "expect(clippy::disallowed_methods",
        ]
        .iter()
        .any(|s| text.contains(s))
    }
    fn check_dir(dir: &Path) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                check_dir(&path);
            } else if path.extension().is_some_and(|e| e == "rs") && !path.ends_with("app/transport.rs") {
                assert!(
                    !raw_access(&std::fs::read_to_string(&path).unwrap()),
                    "raw transport access in {}",
                    path.display()
                );
            }
        }
    }
    #[test]
    fn rlva_transport_has_one_owner() {
        for s in [
            "use aurora_net::NetClient as Client;",
            "aurora_net::NetClient :: new(mode)",
            "self.net . send (cmd)",
        ] {
            assert!(raw_access(s));
        }
        assert!(!raw_access("self.send(cmd)"));
        check_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"));
    }
}
