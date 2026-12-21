### Messages that follow the Second Life viewer's and Firestorm's interface take
### their text, in English and in its translations, from those viewers'
### indra/newview/skins/default/xui/<lang>/ files (Copyright (C) Linden
### Research, Inc. and The Phoenix Firestorm Project, Inc.; no notice in those
### files: originally the sources' LICENSE, LGPL 2.1), distributed here under
### GPL-3.0-or-later. See NOTICE.md.

### British English overrides of en.ftl.
### Shared with Australian English through catalogue inheritance.

language-name = English (UK)

anim-couple-face-tip = Stand Person B half a metre in front of you, facing you.

joystick-enable-gamepad-hint = Use a recognised controller for avatar movement and camera control.

joystick-center-hint = Centre the controls and release all buttons after changing settings, switching modes or returning to this window.

joystick-zoom = Zoom (analogue axis)

joystick-zoom-hold-hint = Assign a button or trigger, then hold it while moving the zoom axis. Other camera actions on that axis pause. Centre the axis after release to resume them. In relative mode, the zoom does not change on release, and a quick double-press resets it to the reference field of view.

joystick-axis-hint = Click to assign, then move an axis. The dominant movement is selected. If the gesture remains diagonal, release and try again. Choose None to disable the axis, or press Esc to cancel. Invert reverses the direction for both Avatar and Camera. Each has its own gain (0 disables it) and dead zone around the centre (0 to 1).

toolbar-seg-middle = Centre

toolbar-align-center = Centre aligned

toolbar-align-middle = Centre aligned

toolbar-edit = Customise interface…

toolbar-interface-edit = Customise interface

build-create-center-on-prim = Centre on prim

director-key-time-tip = Set when the camera reaches this keyframe. Changing this time moves only this keyframe, within the range set by its neighbours.

director-lock-on-tip = Keep the target in the centre of the view wherever you move the camera, without keyframes. A keyframe added while the view is locked is locked on this target, even if you choose another target later. Each keyframe has its own lock, set in its row on the Track tab.

director-key-color = Background colour

director-key-color-tip = Fill the empty background with one flat colour, green at first: a green screen, to key out when editing the film. Choose a colour the subject does not wear.

director-shot-orbit-tip = Move the camera around the centre, looking at it, from where it is now.

director-shot-dolly-zoom-tip = Move the camera closer to the centre (or farther away) while widening (or narrowing) the lens. The subject remains the same size while the background stretches or closes in. This is the vertigo effect.

director-shot-crane-tip = Raise the camera straight up, still looking at the centre.

director-shot-push-in-tip = Move the camera forward along the view, never past the centre.

director-shot-fly-over-tip = Fly the camera over the centre and on to its other side, looking ahead and down.

director-shot-arc-tip = Set how far around the centre the camera goes. 360° is one full turn.

director-shot-distance-tip = Set how many metres the camera travels.

director-shot-rise-tip = Set how many metres the camera rises.

director-shot-over-tip = Set how many metres the camera flies above the centre or above its current height if that is higher.

director-shot-around = Centre

director-shot-no-room = No room for this shot from here: the camera is on its centre, or the lens is already at its limit.

director-shot-radius-tip = Set the orbit distance from the centre in metres. Live uses the current distance of the camera, so the orbit starts where the camera is.

director-shot-height-tip = Set the orbit height above the centre in metres. Live uses the current height of the camera.

director-shot-climb-tip = Set how many metres the camera climbs (or descends) from the start of the orbit to its end, making a spiral.

director-output-format-tip = Choose the format the film is written as. A format this ffmpeg does not support is greyed out.

director-title-centre = Centre

director-title-color = Colour

director-title-color-tip = Change the title colour.

login-accounts-confirm-mfa = Forget the 30-day 2FA authorisation for { $name }? A new code will be requested at the next login.

login-accounts-confirm-remove = Remove { $name } from this viewer and forget its saved password and 2FA authorisation?

ui-login-store-waiting-mfa = Reading your remembered 2FA authorisation from the system credential store. If your system asks, unlock it, or type a code from your authenticator app.

ui-login-store-refused-mfa = The system credential store did not give your remembered 2FA authorisation: it is locked, refused access or is not running. Unlock it and try again, or type a code when asked.

import-local-meters = Assume units are metres

import-physics-resolution-help = Adjust the precision of the 3D grid used to analyse the collision shape ({ $voxels } voxels). Higher settings can preserve finer details, but take longer and use more memory.

import-cancelled = Cancelled

import-preview-colors = Preview colours

import-base-color = Base colour

inventory-syncing = Synchronising…

inventory-synced = Synchronised

toolbar-command-wearable-favorites = Favourite wearables

inventory-tab-favorites = Favourites

ao-invalid-note = This notecard contains no recognised animations. Put it in the same folder as the animations it names.

notecard-markdown-help-code = Use a ```lsl block for the script editor’s colours. In Edit: Tab indents, Shift+Tab outdents, Enter keeps LSL indentation and closing braces align with their opener. Ctrl+K comments selected LSL lines; Ctrl+Shift+K toggles a block comment. Pasted text stays unchanged.

bug-account-needed = A GitHub account is required. Authorisation takes place in your browser.

bug-authorize-browser = Open authorisation page

bug-cancel-auth = Cancel authorisation

bug-github-denied = GitHub denied authorisation or access. Use the browser option or check the app’s installation.

bug-github-expired = The authorisation code expired. Connect again.

bug-github-unauthorized = The GitHub authorisation expired or was revoked. Connect again.

ui-options-metalfx-fg-help = Use Apple MetalFX frame interpolation to show up to twice as many frames on screen: it makes one between each two the viewer draws. It adds about half a frame of delay, and fast motion or new particles can leave artefacts. Not used in VR or for photos.

ui-options-fsr-fg-help = Use AMD FidelityFX frame interpolation to show up to twice as many frames on screen (with vertical synchronisation, the drawn frames settle at half the refresh rate). It adds about half a frame of delay, and fast motion or new particles can leave artefacts. Not used in VR or for photos.

ui-options-favorites-access = Favourites access

ui-options-favorites-access-help = Choose where to access favourites: from a button and menu in the place island, a favourites bar below the top bar or a button and grid in the dock.

ui-options-traffic-indicator-help = Show a small curve of network traffic in the system island, coloured by losses, like the indicator in the Legacy Viewer. Click it to open Performance › Network.

favorites-filter = Filter favourites

favorites-empty-title = No favourites yet

favorites-empty-text = Favourites are the landmarks in the Favorites folder of your inventory, as in the Legacy Viewer. Click the star at the end of the place island to add your current location.

favorites-add-here = Add this place to favourites

favorites-already-there = already in your favourites

favorites-row-empty = No favourites. Drag a landmark here, or click the star to add this place.

favorites-row-fold = Collapse favourites bar

favorites-row-unfold = Expand favourites bar

favorites-no-match = No favourite matches the filter.

bug-demo-title = Example: a texture stays grey

bug-demo-actual = A panel stays grey. This is a sample report, not a real bug.

language-file-help = Use a Fluent (.ftl) translation file in place of the selected language. The file must use the catalogue format of the viewer. The viewer loads it at startup and displays missing messages in English.

common-add-to-favorites = Add to favourites

ui-contacts-add-or-remove-a-group-from-favorites = Add or remove a group from favourites

ui-place-details-add-to-favorites-bar = Add to favourites bar

ui-options-synchronizes-frames-with-the-monitor-refresh-rate-no-tearing = Synchronise frames with the monitor refresh rate (no tearing, slightly higher latency). Default is off.

ui-options-blend-order-help = Choose how to sort transparent surfaces. Standard sorts them object by object, as the Legacy Viewer does, so surfaces that cross or sit inside one another can appear in the wrong order. Exact composes them in their true order at each pixel, regardless of object, at a cost in GPU time and video memory. Its levels set how faint a layer must be to be blended with its neighbours instead of placed individually. Full places every layer, and Fast costs the least. Stochastic estimates that order from 8 random samples per pixel, averaged over frames. It is close to Exact when still, with faint grain and a softer image in motion, and it is the only one of the two that also works with MSAA. With MSAA, Standard is used in place of Exact.

ui-options-dlss-update-licence = sl-ngx was not updated because NVIDIA’s DLSS licence changed after it was installed. Run { $script } to read the licence and update.

ui-options-dlss-not-installed = NVIDIA’s DLSS files are not installed. Click Install NVIDIA DLSS below to download them from NVIDIA after you accept NVIDIA’s licence. Restart the viewer to start DLSS. The files are saved in { $folder }.

ui-options-dlss-install-help = Download DLSS from NVIDIA and set it up after you accept NVIDIA’s licence.

ui-options-dlss-install-fetching = Loading NVIDIA’s licence…

ui-options-dlss-install-intro-windows = DLSS is made by NVIDIA and is not part of Aurora. The viewer downloads it from NVIDIA (about 58 MB) and sets it up. Read and accept NVIDIA’s licence first:

ui-options-dlss-install-intro-linux = DLSS is made by NVIDIA and is not part of Aurora. The viewer downloads it from NVIDIA (about 118 MB) and builds its library with g++. Read and accept NVIDIA’s licence first:

ui-options-colored-sky-ambient = Coloured sky ambient

ui-options-pbr-rendering-hint = Turn this off to save video memory. Aurora keeps the base colour and transparency (alpha) of objects and terrain and skips the secondary PBR texture maps.

ui-options-colored-sky-ambient-help = Light with the full-strength ambient colour of the sky, as the first PBR viewers did, instead of a softened ambient that linear and HDR skies turn grey. Warm or tinted skies colour the interiors again. Classic skies have the same colour either way and are only slightly brighter. Differs from the Legacy Viewer.

ui-options-planet-curvature-help = Draw the world on a round planet. Open water falls away to a real horizon instead of extending to eye level, with the sky below it. Only the view changes. Regions, physics and what others see remain flat. On Earth, the drop within the draw distance is a few centimetres and is visible on the far sea. Differs from the Legacy Viewer.

ui-options-planet-radius-help = Adjust the radius of the drawn planet, in kilometres. The radius of the Earth is 6,371 km, so from 10 m up the sea ends about 11 km away. A smaller planet brings the horizon closer.

ui-options-far-terrain-distance-help = How far the distant land goes, in kilometres. 0.25 km fills in about one region around you. With planet curvature it ends at the horizon

ui-options-login-favorites = Show my favourite landmarks at login

ui-context-attach-cancelled = Attach cancelled.

ui-options-above-this-limit-the-avatar-appears-as-a-gray = Above this limit, the avatar appears as a grey silhouette without attachments (as in the Legacy Viewer; far right: unlimited).

app-aurora-viewer-unable-to-initialize-vulkan = { "Aurora Viewer: could not initialise Vulkan: " }{ $e }

app-aurora-viewer-unable-to-initialize-metal = { "Aurora Viewer: could not initialise Metal: " }{ $e }

demo-region-notecard-rules-text = Rules of the Aurora demo estate: build tidily, keep your scripts light, be kind to your neighbours.

demo-land-welcome-to-the-aurora-demo-estate-by-buying-land = { "Welcome to the Aurora Demo estate.\u000A\u000ABy buying land on this estate, you agree to the following rules:\u000A\u000A1. Builds must fit the estate’s Nordic theme.\u000A2. No advertising boards visible from neighbouring parcels.\u000A3. Background sounds (parcel music, sound scripts) must stay within your parcel.\u000A4. Parcels left unused for 90 days may be reclaimed.\u000A\u000AThank you for keeping Aurora’s plaza welcoming to everyone." }

color-picker-title = Colour picker

color-picker-help = Choose a colour using RGB, LSL, hexadecimal or hue / saturation / lightness. Use the eyedropper to sample the tint of an object face. Drag the current colour onto a slot to save it. Click Cancel to revert to the original colours.

color-picker-original = Original colour

color-picker-mixed = Mixed colours

color-picker-current = Current colour

color-picker-original-mixed = The faces have different colours. Click Cancel to revert each face to its original colour.

color-picker-save-hint = Drag the current colour onto a slot to save it.

color-picker-save-slot = Save the current colour here

color-picker-saved = Colour saved in the palette.

color-picker-apply-hint = Preview the colour on the object while choosing.

color-picker-open = Open the colour picker

ui-minimap-auto-centering = Automatic centring

build-ui-tools-center = Centre

ui-worldmap-center-map-on-my-position = Centre map on my position

contacts-import-hint = Choose settings_friends_groups.xml from your Legacy Viewer account folder, or an exported contact set. Members are merged; existing colours and nicknames are kept.

contacts-import-success = Contact sets imported ({ $count }). Existing members, colours and nicknames were kept.

demo-choose-a-color-for-the-water = Choose a colour for the water:

ui-options-distance-in-name-tags-help = Show the distance after the name, in the colour of its range: within chat, within a shout, farther.

ui-options-object-chat-bubbles-hint = Show what objects say nearby above them, for 24 seconds, in the Objects colour of Appearance › Messages. Aurora only.

ui-options-names-by-distance = Names coloured by distance

ui-options-names-by-distance-help = Colour names by range (within chat range, within shout range, or farther), as in the radar. Names coloured by relationship or by a contact set are not affected.

common-behavior = Behaviour

app-login-canceled = Login cancelled.

ui-options-blocked-chat-greyed = Greyed

ui-options-unread-mark-hint = How the Conversations list marks a conversation with unread messages: a tick at its left edge, a grey pulse behind the entry, or a grey glow around its image. The pulse and glow animate when a message arrives, then remain faint until the conversation is read.

ui-options-flash-conversations-button-hint = Softly flash the Conversations button in violet when a message arrives while the window is closed, then leave it coloured until the window is opened. When the window is minimised, its bar flashes instead and remains coloured while messages are unread.

common-color = Colour

ui-contacts-friend-list-color-based-on-contact-set = Friend list colour based on contact set

ui-options-name-tag-color = Name colours

ui-options-names-by-relation = Colour the names by relation

ui-contacts-default-color = Default colour

ui-options-colors = Colours

ui-options-default-colors = Default colours

ui-options-customize-colors-icons-and-the-toolbar-in = Customise colours, icons and the toolbar in:

common-create-favorite = Create favourite

landmark-create-favorites-bar = Favourites bar

landmark-star-in-favorites = In Favourites: { $name }
    Click to edit it

landmark-star-add-favorites = Add to Favourites

ui-login-favorites = Favourites

app-destination-not-recognized = Destination not recognised.

ui-options-backup-save-help = Save the settings, colours, shortcuts, bars, window layout, skin and the settings files of each account (contact sets, voice volumes, blocked assets…) to one file, to restore them after a reset or on another computer. Login details and your GIF service keys are not included.

ui-options-backup-part-settings = Settings, with the colours, shortcuts and bars

uninstall-second-factor = Second-factor authorisation of { $user } ({ $grid }), in the credential store

uninstall-crash-reports = GitHub authorisation of crash reports, in the credential store

ui-options-toast-friends-seconds-aurora = For toasts in Legacy style (Preferences › Aurora › Notifications). The Aurora notification centre uses its own timing.

ui-options-ims-in-notification-center-hint = Keep message toasts in the notification centre until their conversation is read. When off, as in the Legacy Viewer, they are only in the Conversations window.

ui-options-keywords-on-hint = Colours the messages that hold one of your words and plays a sound when they arrive.

ui-options-keywords-color = Change the message colour

ui-options-camera-offset-from-the-avatar-in-meters-x-forward-y = Set the offset from the avatar, in metres: X forward, Y left, Z up (Ctrl+wheel raises the camera).

dev-toolbox-help = Debug tools in one place. Each button has an identifier (J2, L1…) that does not depend on the language: an agent or a developer can ask you to press one and to paste what it copies, instead of your whole log. Customise to move the buttons; right-click a button to pin it to Favourites.

dev-toolbox-customize = Customise

dev-toolbox-pin = Pin to Favourites

dev-toolbox-unpin = Unpin from Favourites

dev-toolbox-group-favorites = Favourites

ui-places-move-to-favorites = Move to Favourites

ui-chat-gif-favorites = Favourites

ui-chat-gif-no-favorites = No favourite yet: hover a GIF and click its star.

ui-land-options-prevents-scripts-from-pushing-people-useful-for-preventing-abusive = Prevents scripts from pushing people. Useful for preventing abusive behaviour on your land.

ui-profile-let-other-residents-know-your-favorite-places-in-second = Let other residents know your favourite places in Second Life.

ui-places-drag-a-landmark-here-to-add-it-to-your = Drag a landmark here to add it to your Favourites.

common-favorites = Favourites

ui-options-always-show-teleport-cancel-help = Shows Cancel on the teleport screen even when the region says the teleport cannot be cancelled. The region still will not cancel those, and RLVa restrictions can still hide the button.

ui-options-pointer-look-help = Shape used when no special action cursor is active. The theme arrow uses the active theme’s colours.

ui-options-high-contrast-help = For low vision: white text on opaque black surfaces, one light accent and a visible border around buttons, fields and windows, instead of the skin colours. All text has a contrast of at least 7:1 against its background.

ui-options-high-contrast-skin = While high contrast is on (Accessibility), it replaces the skin colours.

ui-options-interface-colors = Interface colours

ui-options-interface-colors-high-contrast = High contrast is on and uses its own colours. These colours return when it is disabled.

ui-options-accent-color = Accent colour

ui-options-all-interface-colors = Every interface colour

ui-options-color-blindness = Colour blindness

ui-options-color-blindness-help = The interface colours adapt to your colour vision. Information shown by colour (online, away, busy, success, warnings, errors…) remains easy to distinguish. Status dots also differ in shape.

ui-options-color-blindness-strength-help = 100% for a full deficiency (-anopia), less for a milder one (-anomaly) that still sees some of the colour.

colorblind-off-help = The usual interface colours.

colorblind-mono = Achromatopsia (no colours)

colorblind-mono-help = Everything in shades of grey, the meaningful colours at clearly different lightnesses.

ui-appearance-portrait-grey = Grey

ui-options-night-sky-brightness-help = How bright the real stars are, from half to four times the catalogue brightness. Default is twice the catalogue brightness, so they are visible over a night sky that is not quite black.

ui-options-probe-influence-turquoise-for-automatic-purple-for-manual-gray = Probe influence: turquoise for automatic, purple for manual, grey for not yet captured

build-ui-floaters-intersections-up-to-meters = Intersections up to (metres)

build-mesh-behavior = Object LOD behaviour

ui-bars-customize-bars = Customise interface

ui-options-mute-when-minimized = Mute when minimised

ui-options-mute-when-minimized-or-hidden-help = No sound at all while the viewer is minimised (losing the focus is not enough). On Wayland, also while its window is not shown: on another workspace or, on some desktops, entirely covered by another window. The microphone is off meanwhile.

ui-minimap-custom-marker = Custom colour…

ui-avatar-mark-title = Marker colour

world-inventory-preview-pbr-material-color-metallic-roughness-double-sided-base-color = { "PBR material\u000A\u000AColour: " }{ $value0 }{ "\u000AMetallic: " }{ $value1 }{ "\u000ARoughness: " }{ $value2 }{ "\u000ADouble-sided: " }{ $value3 }{ "\u000ABase colour texture: " }{ $value4 }{ "\u000ANormal texture: " }{ $value5 }{ "\u000AMetallic / roughness texture: " }{ $value6 }{ "\u000AEmissive texture: " }{ $value7 }

ui-appearance-favorites-to-top = Favourites to top

ui-options-screen-indirect-intensity-help = How much light the surfaces around bounce: 1 is a physical bounce, higher shows the colours more.

ui-options-screen-indirect-light-help = Light bounced by the surrounding surfaces (a lit wall colours the floor beside it), added on top of the GTAO occlusion, which does not change. Costs about a tenth of a millisecond more on the graphics card.

ui-inventory-controls-favorites-tab = Favourites tab

ui-chat-blocked-show = Lines from residents you blocked: Show puts them here, greyed.

common-customize = Customise

build-ui-features-center-point = Centre point

build-ui-object-position-meters = Position (metres)

ui-options-light-positions-and-radii-in-their-colors = Light positions and radii (in their colours)

build-ui-tools-drag-the-colored-bands-to-rotate-the-object = Drag the coloured bands to rotate the object.

ui-minimap-center-map = Centre map

region-restart-cancelled-title = Restart cancelled

region-restart-cancelled-text = A manager cancelled the restart of { $elide ->
       *[other] { $region }
    }.

region-restart-minimize = Minimise

region-restart-neighbour = Neighbour region: { $region }

region-restart-chat-cancelled = The region restart was cancelled.

ui-appearance-gallery-remove-from-favorites = Remove from favourites

controls-orbit-tip = Orbit around the focus: press and pull. Click the centre to return.

camera-position-hint = In metres from the avatar: X forward, Y left, Z up. Ctrl+wheel raises the camera, Shift+wheel the focus point.

build-ui-texture-repeats-meter = Repeats / metre

ui-options-no-neighbour-regions-help = Do not connect to the neighbouring regions: lighter on the network and the computer, but they are not shown, crossings on foot or in vehicles are less reliable and a teleport may be needed. Takes full effect after the next teleport.

report-abuse-category-55 = Harassment > Targeted behaviour intended to disrupt

ui-options-below-the-name-from-green-to-red-based-on-2 = Below the name, from green to red based on the complexity limit (like the Legacy Viewer); grey for yourself

ui-options-each-object-s-tested-sphere-green-drawn-red-outside = Sphere tested for each object: green drawn, red outside view, orange too far, grey too small

ui-profile-delete-this-favorite = Delete this favourite?

common-remove-from-favorites = Remove from favourites

ui-emoji-favorites = Favourites

ui-emoji-favorite = Favourite

ui-emoji-no-favorites = No favourite yet: right-click an emoji to keep it here.

ui-options-vertical-synchronization = Vertical synchronisation

ui-perf-vertical-synchronization-frame-rate-limit-presentation-render-thread-wait = Vertical synchronisation, frame rate limit, presentation, render thread wait

build-ui-texture-synchronize-materials = Synchronise materials

build-ui-object-size-meters = Size (metres)

ui-options-tone-mapping-mix-help = Mix between the linear and the tone mapped colours (0.7 as in the Legacy Viewer).

ui-options-all-settings-graphics-interface-fonts-chat-sound-and-voice = All settings (graphics, interface, fonts, chat, sound and voice, controls, shortcuts, colours, cache) return to their defaults. Username, grid and window size are retained.

ui-options-about-camera = Viewpoint, movements, behaviour and mouselook.

ui-options-about-appearance = Font, text size, colours and skin.

ui-fun-cat-warning-body = What comes next flashes: the whole view changes colour and brightness very quickly, in time with music. It can trigger seizures in people with photosensitive epilepsy, even in someone who never had one.

ui-options-color-and-sharpness = Colour and sharpness

ui-options-crash-github-hint = Forgets the GitHub authorisation kept on this computer for crash reports. It can also be revoked on github.com, in Settings › Applications.

ui-options-all-colors = Every colour

ui-options-color-vision = Colour vision

session-object-actions-inventory-transfer-canceled-by-the-simulator = Inventory transfer cancelled by the server.

login-camera-limits = As in the Legacy Viewer, the camera is again limited to the draw distance and stops in front of walls and objects. To disable these limits again, enable “Unrestricted camera” and “Disable camera collisions” in Preferences › Camera › Behaviour.

build-ui-floaters-unit-meters = Unit (metres)

demo-teleport-access-neighbour = Adult neighbour (demo)

photo-look-colors-1970 = 1970s colours

photo-look-focus = Centre Focus

photo-look-linearize = Linearise

photo-look-posterize = Posterise

photo-look-color-shift = Colour Shift

photo-looks-catalogue = Filter catalogue

photo-looks-catalogue-fold = Show or hide the catalogue

photo-looks-replace-tip = Replace: a click in the catalogue swaps the chosen card instead of adding a new one

photo-looks-favorites = Favourites: every filter you starred

photo-looks-favorites-empty = No favourite filters. Point at a filter and click its star to show it first in its list, and here.

photo-looks-favorite = Add to favourites

photo-looks-unfavorite = Remove from favourites

photo-knob-border-color = Border colour

photo-knob-tint = Glow colour

photo-knob-hue = Colour kept

photo-knob-color = Colour

photo-knob-bar-color = Bar colour

photo-looks-color = Colour

world-look-help = Filters and LUTs on the 3D view all the time, apart from the photos’ ones. The interface is never coloured.

photo-look-a-bleach-bypass-tip = Washed-out colours and hard contrast, as a film that skipped its bleach

photo-look-a-instant-tip = Soft warm colours, raised blacks, darker corners and a white border

photo-look-a-chrome-tip = Rich saturated colours with a little contrast, like a slide film

photo-look-a-vivid-tip = More saturated colours and a little contrast

photo-look-a-faded-tip = Raised blacks and softened colours

photo-look-a-keep-tip = One colour kept, everything else in black and white

photo-look-a-old-lens-tip = A little distortion, colour fringes, a soft glow and darker corners

photo-look-a-vhs-tip = A videotape: torn lines, colour fringes, noise and scan lines

photo-look-a-glitch-tip = Bands torn sideways and the colours split apart

photo-look-a-oil-paint-tip = Flat strokes of colour that keep the edges

photo-look-a-miniature-3d-tip = A blur by distance around the focus and vivid colours: the scene looks like a model

photo-look-a-subject-tip = The surroundings of the focus distance greyed and darkened

photo-vf-timer-cancelled = Self-timer cancelled

photo-vf-help-guide-text = Guide: thirds, golden ratio, diagonals, centre

photo-guide-center = Centre

ui-places-all-hint = Landmarks, favourites and places visited

ui-places-favorites-hint = Drag to reorder the favourites bar.

ui-places-add-favorite = Add to favourites

ui-places-remove-favorite = Remove from favourites

ui-places-no-favorites = Click the star of a landmark to add it to your favourites.

ui-bars-open-favorites = Open Places › Favourites

ui-options-window-scale-help = Drag to resize the windows, dialogs and notifications live. The centre is the default size (100%). You can also type a percentage and press Enter.
ui-options-bar-scale-help = Drag to resize the top bar, the toolbars, the chat bar and the menus they open live. The centre is the default size (100%). You can also type a percentage and press Enter.

ui-env-editor-cloud-color = Cloud colour

ui-env-editor-sun-color = Sun & moon colour

ui-env-editor-fog-color = Water fog colour

monitor-info-textures-given-back = { $place ->
    [gaming] Gaming mode: the textures have given their video memory back to your other programs. They load again when gaming mode ends.
    [minimized] Window minimised: the textures have given their video memory back to your other programs. They load again when you come back.
   *[behind] Window in the background: the textures have given their video memory back to your other programs. They load again when you come back.
}

monitor-row-scene = Scene and synchronisation

monitor-row-sync = Object synchronisation

monitor-desc-scene = Culling and draw lists, synchronisation of the objects received from the network, particles, lights and reflection probes.

monitor-desc-world = UDP circuits with the region and its neighbours: object updates, movements, acknowledgements.

monitor-region-neighbour = Neighbour

monitor-huds-help = Detaching the HUDs you are not using saves memory and can make the viewer faster; they are often heavily scripted too. Minimising a HUD does not detach it.

monitor-child-agents = + { $count } in neighbouring regions

crash-github-waiting = Waiting for your authorisation on GitHub…

bug-vsync = Vertical synchronisation

script-external-started = External editor opened. Its saves are synchronised with the script.

script-preferences-colors = Editor colours

script-preferences-reset-colors = Theme colours

script-preferences-optimize = Script optimiser

script-preproc-directive = Invalid or unrecognised preprocessor directive.

script-preproc-cancelled = Preprocessing cancelled.

build-place-tip = Then click a surface or the ground: the selection goes against it, centred on the point, shown there as a hologram (P turns it on or off, Esc off).

build-place-offset-tip = How far off the surface it goes (metres, along the surface’s normal); negative sinks it in.

script-color-hint = Possible colour: click to open the colour picker.

radar-opt-color-names = Colour names by distance

ui-options-reset-windows-text = Every window is reset to its default place and size, and a minimised window opens expanded. Your settings are kept. You can still undo for a few seconds.

ui-options-aurora-profiles-help = A header with an image, badges and actions, with content in cards, or Legacy Viewer-style windows with tabs such as Second Life, Feed and Favourites. Both styles apply to avatars and groups.

ui-options-aurora-rez-effect-help = An object or avatar appearing while you watch: a glowing grid while it loads, then a line of light that reveals it. Or grey until it has loaded, like the Legacy Viewer. Off with Reduce animations.

ui-options-aurora-rez-effect-classic = Grey (Legacy)

ui-options-aurora-ground-feet-help = Replace Legacy Viewer-style foot placement with Aurora’s adaptation to slopes and individual steps. Foot lifts and high-priority poses still take precedence. When off, native standing, crouching and recovery animations use the standard behaviour. The two corrections never accumulate.

ui-options-aurora-animation-clock-experimental = Experimental: synchronised playback is still being validated on the grid for avatars and Animesh. Legacy remains the default.

ui-options-aurora-animation-clock-help = Avatars and Animesh. The synchronised clock follows elapsed time from the first received signal, including after late loading or editing. Legacy starts at loading and resumes from the paused pose after editing.

ui-options-aurora-animation-clock-synchronized = Synchronised clock

ui-options-plates-friend-tint-help = Use a light shade of the friends’ colour (Name colours) to spot them in a crowd. The background of a contact set takes precedence.

ui-options-plate-shift-click-help = Independent action with Shift held on someone’s plate. Alt and Ctrl+Shift keep their usual behaviour.

ui-options-plate-ctrl-click-help = Independent action with Ctrl held on someone’s plate. Alt and Ctrl+Shift keep their usual behaviour.

ui-options-chat-logs-legacy-append-only = Both First Last.txt and first_last.txt are recognised. Aurora adds new lines to the existing files and never rewrites or renames them.

ui-options-chat-logs-show-help = When a conversation opens, the end of its file is shown greyed above the new messages.

search-land-sort-per-meter = Price per metre

marketplace-listings-initializing-title = Initialising Marketplace.

search-group-enrollment = Enrolment

region-int-delay-cap = Other: from 15 seconds to 1 hour. The restart can be cancelled until the end, here or from the pill in the header.

region-terrain-heights-desc = Low: highest point of texture 1. High: lowest point of texture 4. In metres.

ui-land-manage-see-avatars = See and talk from the neighbouring parcels

ui-group-create-cost-to-join-tip = Choose whether new members must pay an enrolment fee.

ui-group-create-rating-tip = Maturity ratings designate the type of content and behaviour allowed in a group.

ui-group-profile-open-enrollment = Open enrolment

ui-group-notices-drop = Drag an item or landmark from Inventory, Favourites or Places (copy + transfer)

ui-group-admin-fee = Enrolment fee

group-ability-member-options = Toggle “Open enrolment” and change “Enrolment fee”

group-ability-member-options-help = Toggle “Open enrolment” to let new members join without an invitation, and change the “Enrolment fee” in General.

currency-bought = { "Thank you for your payment!\u000A\u000AYour L$ balance will be updated when processing completes. If processing takes more than 20 minutes, your transaction may be cancelled. In that case, the purchase amount will be credited to your US$ balance.\u000A\u000AThe status of your payment can be checked on the Transaction History page of your account." }

import-mesh-account-denied = This account is not authorised to upload meshes.

shape-meters = Metres

texture-library-manage = Organise in inventory

voice-show-visualizers = Show voice visualisers

voice-show-self = Show my own voice visualiser

movement-pass-cancelled = Passage cancelled.

bridge-disabled = The Aurora bridge is turned off in Preferences › Aurora › Behaviour.

water-effects-absorption = Depth colour and underwater haze

import-collision-analyzing = Analysing…

poser-bridge-disabled = Requests are sent through the Aurora bridge. The bridge is disabled in Preferences › Aurora › Behaviour.

poser-hint-position = metres, avatar axes · the chain follows
poser-hint-position-only = metres, avatar axes · this joint only

poser-hint-scale = factors · centre cube = uniform

poser-ball-scale = Cubes in-world: one axis, centre: uniform

poser-bone-forehead-center = Forehead centre

poser-bone-brow-center = Eyebrow centre

poser-bone-nose-center = Nose centre

poser-bone-lip-lower-center = Lower lip centre

poser-bone-lip-upper-center = Upper lip centre

poser-position = Local position (metres)

poser-close-confirm = Closing stops the pose: its { $count ->
    [one] { $count } edited joint is
   *[other] { $count } edited joints are
    } lost. Minimise the window to keep them.

poser-close-minimize = Minimise

anim-edit-pelvis-bound = Native animation positions must be finite and within -5 to 5 metres per axis.

rlva-im-queries-hint = Recognise @version, @stopim, @list and @except from online residents. Listing restrictions asks for permission.

rlva-legacy-naming = Recognise legacy attachment folder names

rlva-legacy-naming-hint = Also recognise point folders such as Chest, .chest and Outfit (chest).

set-editor-colour = Colour

set-editor-tab-behaviour = Behaviour

set-editor-shown-on = Show set colour on

set-editor-colour-custom = Custom colour

build-ui-floaters-limit-select-distance = Limit select distance (metres)

build-ui-floaters-limit-drag-distance = Limit drag distance (metres)
ui-options-scripts-colors-note = The editor’s colours are chosen in its own settings, beside their preview.

build-layout-organize = Organise options…

build-layout-finish = Finish organising

blender-shape-changed = The worn shape or its Modify permissions changed. Transfer cancelled.

ui-pay-terminal-cancelled = Payment cancelled

blender-live-upload-materials = Includes base colours and textures. Upload PBR materials separately.

blender-live-invalid-color = Empty surface or invalid material colour.

inventory-menu-favorites = Favourites

inventory-menu-organize = Organise

inventory-menu-finish = Finish organising

scene-menu-customize = Customise this menu

blender-live-warning-textures = Textures skipped, plain colour shown

parcel-visibility-same-owner = Include neighbouring parcels with the same owner

demo-parcel-visibility-neighbour = Same owner’s neighbouring parcel

parcel-visibility-same-group = Include neighbouring parcels with the same group

parcel-visibility-same-group-help = Match the current parcel’s assigned group, or its owning group if deeded. Neighbours may be assigned to that group or owned by it. Parcels without a group do not match.

parcel-visibility-always-visible-help = These parcels remain visible while filtering, regardless of their owner or group. Add the current parcel or select a neighbour in About Land and add the selected parcel. Remove an entry to restore the normal filtering rules.

demo-parcel-visibility-pinned = Always-visible neighbour

demo-parcel-visibility-long = Aurora Observatory and Northern Gardens — Visitor Centre and Exhibition Pavilion

portal-help = Opens four metres ahead for two minutes, for you alone: nobody else sees it. Walk through to travel. If it appears too close, move away first, then return.

wearable-tint = Colour

wearable-group-skin-color = Skin colour

wearable-group-hair-color = Hair colour

wearable-param-99 = Eye colour

wearable-param-108 = Rainbow colour

wearable-param-112 = Rainbow colour

wearable-param-700 = Lipstick colour

wearable-param-705 = Blush colour

wearable-param-708 = Outer shadow colour

wearable-param-712 = Inner shadow colour

wearable-param-714 = Eyeliner colour

wearable-param-715 = Nail polish colour

about-tab-licences = Licences

about-licence-title = Aurora Viewer’s licence
about-credits-authors-intro = Aurora Viewer ports the code of the Second Life viewer, Firestorm and Alchemy. Those who wrote or changed the code it follows, as its licences credit them:

particle-editor-start-color = Start colour

particle-editor-end-color = End colour

particle-editor-blend-dest-color = Destination colour

particle-editor-blend-src-color = Source colour

particle-editor-blend-one-minus-dest-color = 1 − destination colour

particle-editor-blend-one-minus-src-color = 1 − source colour

particle-editor-flag-interpolate-color = Interpolate colour

inventory-favorites-show-parent-folders = Show parent folders in Favourites

inventory-favorites-show-parent-folders-help = Show favourites in their original folder tree. Off by default: favourites appear directly in the list; a favourite folder keeps its contents.

inventory-folder-colors = Folder colours

inventory-folder-colors-help = Add “Folder colour…” to the menu of a folder, to give its icon a colour of your choice. The colours are saved in this viewer only, and nobody else sees them.

inventory-folder-color = Folder colour…

inventory-folder-color-title = Folder colour

inventory-folder-color-custom = Custom colour

inventory-folder-color-private = Only you see these colours.

inventory-folder-color-none = Select a folder to colour it.

ui-weather-northern-lights-colours = Colours

ui-weather-fog-follow-sky = Colour of the sky’s light

ui-weather-fog-follow-sky-tip = The fog takes the colour of the sky light, as the haze does. When off, it has its own colour.

ui-weather-fog-colour-tip = Colour of the fog.
ui-weather-tint = Colour
ui-weather-rain-colour = Rain colour
ui-weather-snow-colour = Snow colour
ui-weather-fall-colour-tip = The colour of what falls, and of what it leaves on the ground and on avatars. White is the plain rain or snow
ui-weather-presets-tip = Sets the colour of what falls, how it falls, the puddles, the fog, the wind’s strength and the debris together; Plain puts them all back as they were at first
ui-weather-thickness-tip = How thick the rain is: clear water is seen through and mirrors the sky; a thick liquid (blood, paint) is not seen through, and its puddles show its own colour, darker and duller
ui-weather-fog-follows-fall = Fog takes this colour
ui-weather-fog-follows-fall-tip = While it falls, the fog takes the colour of the rain or snow (not when it is white)

ui-sea-preset-stylized = Stylised

ui-sea-style-stylized = Stylised

ui-sea-extreme-tip = Lets the sliders go far past any real sea: swell and chop up to six times, hurricane winds, waves tens of metres high. Boats and swimmers ride them too

wearable-favorites-all = All favourites

wearable-favorites-new-folder-tip = Create new favourites folder

wearable-favorites-rename-folder-tip = Rename selected favourites folder

wearable-favorites-delete-folder-tip = Delete selected favourites folder

wearable-favorites-import = Import favourites from the Legacy Viewer

wearable-favorites-import-tip = Link the wearables favourited in the Legacy Viewer into these favourites, with their folders. Items are not copied or moved, and the favourites in the Legacy Viewer are not changed.

wearable-favorites-options-tip = Wearable favourites options

wearable-favorites-remove-tip = Remove wearable from favourites list

wearable-favorites-delete-confirm =
    Delete Favorite Wearables folder “{ $name }”?

    This removes the folder and its favourite links only. Original inventory items are not deleted.

debug-settings-type-color = Colour

ui-options-build-size-hint = Width, depth and height in metres (0.01 to 10).

ui-options-build-beam-color = Beam colour

ui-options-build-beam-color-hint = The colour of your beams, as the others see them too.

photo-looks-not-in-360 = Not drawn in a 360° photo. Only the colour filters are.

app-mac-minimize = Minimise

vr-vibrancy = VR colour vibrancy

vr-vibrancy-help = Adjust headset colour intensity. The default is 1.0.

game-control-crosshair-hint = Draw a crosshair at the centre of the screen while flying the flycam.

notecard-lsl-demo =
    # LSL in a notecard
    Use the **LSL** button, then type as in the script editor.

    ```lsl
    default
    { "{" }
        state_entry()
    { "    {" }
            // LSL colours and indentation
            integer count = 2;
            vector tint = <1.0, 0.5, 0.0>;
            llSay(PUBLIC_CHANNEL, "Hello 🐺");
    { "    }" }
    { "}" }
    ```

toolbar-title = Customise interface
favorites-access-row = Favourites bar below the top bar
ui-options-dlss-fg-help = DLSS compares the last two frames that the viewer rendered and generates an intermediate frame between them for smoother output. It runs on the GPU and adds no CPU work. Frame generation adds a small amount of display latency, which will also affect input. When enabled, the viewer’s frame rate is locked to half the display’s native refresh rate, with the other half provided by DLSS; vertical synchronisation is enforced, and the viewer’s frame rate limit is ignored. Experimental, off by default.
ui-options-flash-unread-hint = Softly flash the entry of a conversation in violet when it receives a message while you read another one, then leave it coloured until it is read.
graphics-saved-help = Select a preset to apply it. Click Save to update that preset, or Save as… to store the current rendering quality under another name. Frame rate limits, vertical synchronisation, hardware and environment are not changed.
ui-options-dlss-fg-help-windows = DLSS generates a frame between every two frames the viewer draws, for smoother motion at the same drawing cost. NVIDIA’s library presents the frames itself and uses Reflex to reduce input latency. Vertical synchronisation is not applied while it runs. Enabling it takes effect after a restart. Disabling it takes effect immediately, and NVIDIA’s library releases the window at the next restart. Requires Windows 10 (20H1) or later with hardware-accelerated GPU scheduling enabled. Experimental, off by default.
ui-options-dlss-reflex-help = Use NVIDIA Reflex to reduce input latency by preventing the graphics card from queueing frames. Frame generation requires Reflex. Boost prevents the GPU from lowering its clockspeed for power-saving reasons. On Linux, the sl-ngx presenter runs Reflex on its own swapchain, which always uses vertical synchronisation (vsync). Windows users should restart Aurora after enabling Reflex, unless frame generation was already enabled. Experimental, off by default.
ui-options-plates-friend-tint = Colour friends’ plate backgrounds
ui-options-spelling-extra-hint = Words in these dictionaries are also recognised as correctly spelled.
director-shot-ccw = Anticlockwise
keybinds-orbit-counterclockwise = Orbit anticlockwise

ui-options-mesh-optimization = Mesh optimisation

ui-options-lod-test-bar = Show the optimisations test bar

ui-options-lod-test-bar-hint = A bar at the bottom of the screen to turn each optimisation on or off with one click, flash the objects it changes, and read what each combination costs (frame rate, graphics card time, triangles).

ui-options-lod-repair-hint = A mesh whose distant versions are nearly empty (it collapses or vanishes a few metres away), have another shape than the close one, or are as heavy as it gets versions generated by Aurora instead, within about a pixel of the original. These versions are computed by the processor in the background, the first time a mesh is seen, then kept in the cache: the processor works harder when you arrive somewhere new.

ui-options-lod-lighten-hint = A mesh with many triangles that does not fill the screen, and what an avatar wears from a few metres away, is drawn from a lighter version generated by Aurora, within about a pixel of the original. From up close it is drawn as uploaded. These versions are computed by the processor in the background, the first time a mesh is seen, then kept in the cache: the processor works harder when you arrive somewhere new.
import-tile-textures-off = plain colours only

import-check-large-detail = It pays the larger fee. At 1024 it costs L$ { $saved } less and still looks sharp from a few metres.

import-adv-show-weights-help = Colours a rigged model by the bones that move it

import-try-look-full-tip = The file's whole materials: normal, metal and roughness, glow. The mesh upload keeps only colours and textures: its materials are uploaded and applied on their own.

import-try-look-upload-tip = What the mesh upload keeps: its faces' colours, and their textures with Include textures.

ui-options-dlss-vr = DLSS is installed, but failed to initialise on your VR headset due to one or more of its prerequisites being disabled or otherwise unavailable. FSR has been activated as a temporary fallback. See log for details.
