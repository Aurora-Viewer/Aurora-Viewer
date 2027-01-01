# All the features

The whole list. For the short version, with pictures, see
[the website](https://auroraviewer.com/features/); for what each release
brought, [the news](https://auroraviewer.com/news/).

In this page, "the Legacy Viewer" means the viewers Aurora learns from: the
Second Life viewer and Firestorm.

[Fast, and smooth](#fast-and-smooth) ·
[Picture](#a-sharper-richer-picture) ·
[The Second Life you know](#the-second-life-you-know) ·
[Photos](#a-photo-mode-like-a-real-camera) ·
[Creators](#creator-tools) ·
[Interface](#an-interface-made-for-today) ·
[Only in Aurora](#only-in-aurora) ·
[Open](#open) ·
[Under the hood](#under-the-hood) ·
[Not there yet](#not-there-yet)

## Fast, and smooth

- **Built for every core.** The work is shared across your processor: while
  the render thread draws one frame, the main thread prepares the next, and
  the big loops of a frame are split between helper threads
  ([who does what](#who-does-what)).
- **The picture keeps moving when you arrive.** Textures and meshes are
  decoded on background threads and written straight into GPU memory, so
  landing in a busy region doesn't freeze the view.
- **Places you know come back at once.** Each texture is kept on disk in a
  form that is read several times faster than the file it came from, and a
  place already visited loads its textures during the teleport.
- **About half the video memory for textures**, with nothing lost to the
  eye: each texture is checked before it is kept compressed.
- **Instant teleports within a region.** The other teleports show your last
  view, blurred, with real step-by-step progress.
- **A graphics card that finally does the work.** It decides by itself what
  is visible and draws thousands of objects in a handful of calls.
- **Faster arrivals**: what you are looking at downloads first, and after a
  teleport the region shows about a second sooner. Downloads keep pace with
  your connection, so avatars come out of the cloud about three times
  sooner, already textured.
- **Fewer hitches in a crowd**: avatars, their outfits and changing
  materials are updated without the little stutters of a busy place.
- **It holds on**: a network blip no longer logs you out (Aurora reconnects
  you right where you were), and a full video memory no longer freezes the
  viewer: Aurora stays within the video memory your graphics driver grants it.
- **Your whole inventory, ready**: it loads in the background from login on,
  so its folders are already filled when you open them.
- **Your whole outfit, every time**: every attachment is worn at login and at
  each outfit change, even in a busy region.
- **The right graphics card on a laptop**: on a PC with an integrated and a
  dedicated GPU, Aurora picks the dedicated one, and you can choose the card
  in Preferences, from the login screen on.
- **Fast with a huge wardrobe**: the Appearance window stays smooth with
  thousands of outfits.
- **Quick starts, every time**: Aurora keeps the graphics pipelines it
  compiled, so a start no longer depends on the driver's own shader cache
  still holding them.
- **Light on a 4K screen**: on large scenes, ambient occlusion is computed
  at half resolution and brought back along the depth, for the same image
  at about a third of the cost.
- **Sharp after a teleport**: in a busy region, texture memory comes down
  once and holds, instead of blurring and sharpening again every few
  seconds.
- **Two viewers on one card**: a window in the background gives its video
  memory back, and pauses its 3D drawing when the card is full, so the one
  in front keeps its frame rate. Aurora also shares the card fairly with the
  other viewers and programs on it, and caps world textures at 512, 1024 or
  2048 pixels if you wish (Preferences › Graphics).
- **AMD FSR 3.1 upscaling** and its native anti-aliasing, on every brand of
  graphics card: the world drawn at 67 % down to 33 % of the window, then
  rebuilt sharp at its size, for more frames per second (Preferences ›
  Graphics › Anti-aliasing).
- **Frame generation** (experimental): FSR Frame Generation on Windows and
  Linux, Apple MetalFX on Macs. On Windows and Linux, the
  [DLSS Compiler/Updater](DLSS.md#the-dlss-compilerupdater) builds your own
  viewer with NVIDIA DLSS.

### Who does what

Aurora shares the work across your processor and hands the heavy lifting to
your graphics card. A frame costs the longer of the main and render threads,
not their sum: while one frame is drawn, the next is already being prepared.

| Who | Does what, side by side |
|---|---|
| Main thread | The world and the interface: prepares the next frame |
| Render thread | Draws the current frame, with two helpers that finish the GPU commands in parallel |
| Frame helpers | Share the big loops of a frame: object placement, draw lists, poses, flexible prims |
| Background tasks | Decode textures and build meshes, always behind the frame's threads, written straight into GPU memory |
| Network | Downloads on its own runtime, from 24 up to 192 at once while your connection keeps up, what you look at first |
| Graphics card | Decides what is visible and draws thousands of objects in a handful of calls (bindless textures, multi-draw-indirect, compute culling) |

Built for today's hardware: Vulkan on Windows and Linux, Metal on macOS
(Apple Silicon), the dedicated graphics card picked on a laptop, AMD FSR 3.1
on every brand of card, and a texture memory budget set automatically from
the video memory your driver grants.

The resource monitor (Performance window) shows the time of each step of the
frame on your own PC.

### Render scale

Preferences › Graphics › Smoothness offers a 50–100% **3D render scale**.
At lower scales, the world is reconstructed and sharpened in one AMD CAS spatial
upscaler (Sharpness 0, or HDR off, keeps a Catmull-Rom reconstruction); controls, HUDs and world labels retain the window's native resolution.
Saved photos render at their requested resolution. Its **Match the display**
switch follows the display's logical resolution instead (50% on a 2× display,
67% on 1.5×), as the Legacy Viewer draws a Retina Mac's world: on by default
on macOS, where a new profile also starts from the Legacy Viewer's Mac
Mid-High values; elsewhere it is off and the default remains 100%.
With AMD FSR 3.1 as the anti-aliasing, FSR's own mode (Native AA, Quality,
Balanced, Performance, Ultra performance) takes the render scale's place.
Bindless texture pages use the adapter's binding-array limit rather than its
ordinary sampled-texture limit, avoiding the former 79-page ceiling on Metal.

## A sharper, richer picture

- **Modern ambient occlusion (GTAO)**: soft, accurate shading in corners,
  under furniture and around avatars, which also keeps reflections out of
  the places light cannot reach.
- **Sun contact shadows**: the small shadows that ground feet, objects and
  folds, where shadow maps are too coarse.
- **Clean sun shadows**: no hatching, no stair steps along curved surfaces.
- **Highlights that hold still**: specular anti-aliasing stops shiny
  surfaces from shimmering as you move.
- **Motion without smearing**: TAA follows each pixel's own motion, so
  moving avatars, animesh and objects stay sharp.
- **Details that stay**: normal maps keep their full strength, foliage,
  fences and hair stay solid in the distance, and textures load as finely as
  you expect close to the camera.
- **Graphics levels matched to your machine**, chosen at first launch: GTAO
  from Medium up, contact shadows from High, and Deluxe (RT): High with the
  sun's and the lamps' shadows and the indirect light ray-traced, on the
  cards with ray queries, at a ray tracing quality of your choice (Low,
  Medium, High) that keeps every traced effect on; per-section resets
  when you want to start over. Save your own settings as named graphics
  profiles and switch between them from Preferences or the FPS counter.
- **Places with hundreds of lamps**: 64 nearby lights shine at once (8 in
  Potato), and up to 4,096 with "Maximum nearby lights" in Preferences ›
  Graphics › Light, for those who want them all: many lamps cost frame rate.
- **HDR, or the older look**: the Legacy Viewer's HDR and Emissive switch,
  on by default, in Preferences › Graphics › Image.
- **A real night sky**: the 8,920 stars you can see with the naked eye, in
  their true places and colours, and the Milky Way, turning with the
  region's day and following today's season. Choose where on Earth you look
  up from (Paris, Tokyo, Sydney… or your own latitude) and how bright the
  stars shine, in Preferences or Personal Lighting; the Legacy Viewer's
  random stars stay one click away.
- **A living sea, snow and far terrain**: the sea of Enhanced water
  (experimental) follows the wind, snow settles as fresh powder and keeps
  footprints, and Far terrain (experimental) takes the land to the horizon.
  Objects fade in and out instead of popping.
- **And also**: rainbows, 22° halos and glow; ray-traced shadows of the sun and
  the lamps and indirect light on the cards with ray queries, shadow maps on
  the others; screen-space indirect light, GPU occlusion and ray-traced
  reflections (all experimental).

## The Second Life you know

- **The same world, the same look.** PBR and legacy materials, EEP skies,
  shadows, reflection probes, mirrors, water, glow and particles, compared
  side by side on the main grid.
- **Nothing to relearn.** The rules, options and defaults you are used to,
  down to the chat commands of the built-in Animation Overrider.
- **Voice, IMs, groups and offline messages**, with a conversation history
  you can search, kept on your disk only, that brings along the history of
  the viewer you used before (Preferences › Chat). Voice comes with noise
  suppression, echo cancellation and gain control, a speaking glow that
  follows each voice, and a resident's volume at the top of their menu.
- **A well-behaved client.** Aurora speaks to the servers the way they
  expect: same messages, same request rates.
- **Shape and clothing editing**, with 82 body and face controls, textured
  mesh previews and saved copies; the editors of skin, hair, eyes, tattoos,
  alphas and the nine clothing types, previewed on you before you save; and
  manual or automatic hover height to keep your feet grounded.
- **Gestures**, with a manager, an editor, chat triggers, shortcuts,
  animations and sounds; they keep their rhythm, and talk to your HUDs on
  negative channels too.
- **Go to and Follow** a resident from their menu: Follow keeps up when they
  run, take off or land. Its compact window adjusts the target distance and
  stops the follow; an optional teleport resumes following when blocked.
- **Your own sky and water**, with EEP sky, water and day-cycle editors,
  personal previews and parcel or region environment settings.
- **Smoother avatars**: movement of the people around you extrapolated and
  smoothed between two server updates.
- **Mouselook that plays right**: hold the right button to zoom, and
  scripted weapons and HUDs hear your clicks — even a scripted attachment
  worn under a mesh body. Hold Alt to free the cursor and click a window or a
  HUD. Pick your crosshair: a dot, a cross, a circle, the Legacy corners or
  your own picture, with its size and colour.
- **Little comforts**: walk backward without turning around, log back in
  still flying, Quickjump to jump and land without the animation delay,
  animations that pause while you edit an attachment, and Help › Grid status
  to see at once whether the grid has a known problem.
- **Unbox in one click**: copy an object's contents into a new inventory
  folder, or wear them straight away, replacing your outfit or adding to it.
- **Sound Explorer**: find which object plays a sound, preview it, point the
  camera at its source, stop it or block it.
- **Experiences that set the scene**: an experience you allow can change
  your sky and water, as its creator meant; Forget or Block puts the shared
  environment back, and so does leaving the region.
- **Shopping in one click**: a vendor sells on a click on its price, a short
  balance opens Buy L$ instead of greying the button, and Buy works from the
  menu of any object for sale.
- **Run your land**: a complete Region / Estate window (people and bans,
  interventions, scripts and physics with Top scripts / Top colliders,
  environment, experiences, covenant, telehub and terrain), in the Aurora
  layout or the classic eight tabs.
- **Livelier water** (experimental, off by default): waves, foam on the
  shores and around what floats, caustics, wakes and an underwater view, each
  effect switched on its own; the built-in AO swims, at the surface and
  underwater.
- **RLVa, when you want it**: the restrictions, exceptions and commands that
  scripted outfits, furniture and experiences rely on (RLV 3.4.3 /
  RLVa 2.4.2). Off by default: turn it on in Preferences › RLVa;
  turning it off releases every restriction at once ([details](RLVA.md)).
- **Everything a region is made of**: prims, sculpts and mesh with their levels
  of detail, and classic or PBR terrain.
- **PBR terrain**: regions whose ground uses PBR materials render with them,
  as in the Legacy Viewer, and estate managers preview a ground-cover change
  on the terrain before they apply it.
- **OpenSim and the Hypergrid**: a grid manager for your grids, and on
  grids without central baking your avatar bakes itself and is seen as you
  dress it. Large regions show their land past 256 m, with the right
  parcel lines and positions; the inventory, outfits, wearables and
  profiles save on grids without AIS; Buy and prices use the grid's own
  currency helper and money symbol. After a Hypergrid teleport the map,
  search and links follow the grid you are on, and a trip that would leave
  worn items behind asks first.
- **Fly where you choose**: Me › Fly override (Ctrl+Alt+V) flies over land
  that forbids it, after a word of caution on the risk of a ban.
- **Voice calls**: nearby voice, one-to-one, group and conference calls,
  invitations, adding participants, and a volume for each of them. Voice is
  WebRTC only; Vivox is not supported.
- **Groups in full**: creation, invitations, notices, roles, abilities, member
  moderation, bans, land contributions, L$ accounts and experiences.
- **Land**: buying land, landmarks, parcel script information, parcel and
  region environments, experience permission prompts and region restart alerts.
- **Avatar tools**: complexity limits, impostors, look-at, rebake, skeleton
  reset, animation controls, and a built-in AO with swimming and water walking
  ([how to use them](AVATAR.md)).
- **Music and media**: parcel music, and media on prims through Aurora's media
  plugins pack, downloaded once you agree.
- **Your history comes with you**: conversations are kept per account and grid
  in the Legacy Viewer's text format, and imported from it and from the other
  approved viewers that write it.
- **Marketplace**: dedicated Marketplace and listings windows.

### Water effects

**Preferences › Aurora › Water** turns on the experimental enhanced water
(off by default): waves, foam, wet shores, caustics, reflections, wakes,
spray and an underwater view, each with its own switch, at the quality you
choose. They are local visual effects: objects and avatars keep the
simulator's physics.

## A photo mode like a real camera

<img width="1920" height="1025" alt="The photo viewfinder: rule of thirds, the autofocus point locked on an avatar's face, the camera pad, the focal ring and the exposure readouts" src="screenshots/viewfinder.webp" />

- **A viewfinder, full screen**: the world under a camera's overlay, with
  three display levels from everything to the picture alone.
- **Autofocus that finds faces**: AF-S, AF-C or manual focus. On an avatar
  the focus locks between the eyes and follows them; the AF point turns
  green with a double beep.
- **Lens rings**: focal length, aperture and exposure on rings you drag, or
  on the mouse wheel; Enter is a two-stage shutter.
- **Real depth of field**, on by default, from f/0.5 to f/128 by thirds of a
  stop, with its largest blur and quality to set, and focus peaking in manual
  focus to see exactly what is sharp.
- **Light under control**: a live luminance histogram, exposure lock (AE-L),
  and a level to keep the horizon straight, or tilt it.
- **A camera that goes where you want**: orbit, free or first person from an
  on-screen camera pad, and a 2 s or 10 s self-timer to get into your pose.
- **Up to 8K, or 16K with a custom size**: 4K by default, in PNG, JPEG or BMP,
  to disk, inventory or the profile feed ([how to use it](PHOTO_MODE.md)).
- **A photo roll**: the session's last 10 photos pile up in a small stack in
  the viewfinder; look through them, then upload, e-mail or delete one
  without taking another.
- **Group photos, sharp**: Shift + click adds every avatar of a group shot
  to the focus, while the background keeps its blur.
- **Pose without leaving the shot**: your HUDs answer clicks in the
  viewfinder, and its Poser button poses the avatar over the shot.
- **Light the shot**: a light button above the shutter opens personal
  lighting, and the sky, water and day cycle can change for the photo only,
  or stay after it.
- **Studio lights of your own**: bulbs, spots and softboxes placed around your
  subject, seen by you alone. A spot can project a picture, and a brightness
  below 0 takes light away, to deepen a shadow or calm what is too bright.
- **Paint with light**: Open shutter freezes the world, then you drag a light
  through the picture. It leaves a glowing trail and lights your avatar and the
  place, all the way around if you like; undo, recolor or hide each stroke, and
  the photo is drawn again at its full size.
- **A whole dance in one photo**: Open shutter also records a few seconds of
  you, or of the people you focus on, then puts 2 to 12 of their poses in one
  picture, solid as real dancers or see-through as ghosts. You choose the poses
  afterwards and move the camera around them.
- **A true lens**: turn it on and the photo is made of up to 256 pictures taken
  from all over the lens, for a blur that is right around hair, in mirrors and
  through glass, and lamps that are clean discs.
- **Freeze the world**: every avatar, animation and moving thing holds still
  while your camera stays free, to line up the perfect angle on a pose.
- **Camera presets**: save a whole shot by name and bring it back in one
  click: where the camera stands (held by your avatar, at a place, or
  following an object), the lens, the filters and the light.
- **Quiet photos**: like the Second Life viewer, the shutter is heard around you
  and your avatar plays the snapshot animation; one switch keeps both quiet.
- **Isolate your subject**: your avatar alone, or the avatars and objects you
  click, on a transparent background: a PNG ready for a poster or a profile,
  with soft hair and glass kept partly transparent. Your HUDs too: choose one
  alone and it fills the frame, a clean picture for a shop or a guide.
- **Filters and effects, live**: the Legacy Viewer's 30 photo filters, 36 of
  Aurora's own (film grain, teal and orange, instant photo, halation, chromatic
  aberration, cinema bars, VHS, glitch, oil paint, sketch…) and your own `.cube`
  LUTs from Lightroom, DaVinci Resolve or Photoshop. Stack up to six, each with
  its strength and its own sliders, and compare before / after with a line you
  drag. Some read the scene's depth: a haze that grows with distance, a true 3D
  miniature, a blurred background, the subject standing out. What you see in
  the viewfinder is what the photo gets, at full resolution.
- **Photo quality**: a maximum-quality mode, a keyboard free camera, and one
  Controls window for the camera and movement.
- **Hair, lace and glass in their true order**: transparent surfaces are drawn
  in their Exact order in the photo mode, on every graphics level, with a
  choice of Standard. A Mac cannot draw Exact and keeps Standard.

[How to use the photo mode](PHOTO_MODE.md).

## Creator tools

- **LiveMesh**: see your Blender or Maya mesh in the viewer while you edit it, with
  nothing uploaded. Rigged meshes follow your own avatar, with their weights,
  shape keys and materials; static meshes and linksets become local objects
  you can place on the ground, move, rotate, resize, attach to your body or
  HUD and detach. The Blender plug-in ships with the viewer and installs
  itself, with an SL / Bento starter rig, rigging tools and an import with
  its LODs prepared ([details](BLENDER_LIVE.md)). Preview an animation
  on a saved local model, to see Bento tails and wings move. Textures in
  Blender 3.x colour spaces sync, and accessories rigged to an Avastar body
  dev kit sit where an upload puts them.
- **A poser for photos**: pose yourself, your own animesh, or nearby avatars
  who agree to it, joint by joint: body, face, hands, other bones and
  physics, with a Left / Right / Mirror side choice, a finger grid and
  whole-pose actions. Save poses to a library, export them as BVH or import
  them as an animation, with Ctrl+Z / Ctrl+Y as you go. The pose is seen by
  you only ([details](POSER.md)).
- **An IK workbench**: pose your own skeleton bone by bone, with IK chains,
  limb holds and animation layers, as a base for the animation creator
  ([details](IK_EDIT.md)).
- **Build tools that stay out of the way**: a compact editor you can arrange
  yourself, larger material previews for Blinn-Phong and PBR, a live preview
  of the prim you are about to create, outlines that stay visible while you
  move transparent objects, edit handles you can make bigger, and parcel
  boundary shortcuts in the terrain menus. Default permissions (Inventory ›
  New) apply to everything you create or import. In a busy sandbox, select
  only your own objects, or only the ones you may move; prefer the classic
  editor? Its Legacy layout is one switch away. A selection rectangle takes
  only what it wholly surrounds (one switch to take all it touches), objects
  rez and copy with your active group, BOM textures go in all four PBR maps,
  and grayscale or 16-bit PNG textures upload as they are.
- **Snap to objects and place on surface**: set Snap to Objects and what you
  move goes flush against the objects around it, with purple guides on the
  faces that meet, never pushing through them. Press P to place the
  selection on any surface or on the ground, previewed as a hologram, with
  an offset and the side to put down; a hologram can also show the moving
  object, or where it started. Stretch Textures holds while you resize.
- **Material variants**: the material editor keeps the versions of a material
  together (a coat in red, blue, black…). + makes a new one, Duplicate copies
  the open one with its unsaved changes, and a list with a small ball for each
  opens any of them in the same window. The families are kept on your PC:
  another computer shows separate materials.
- **Area search**: find the objects rezzed around you from World › Area
  search or a toolbar button. Search their name, description, owner,
  creator, group or UUID as you type, keep to the current parcel or reach
  into neighbouring regions, filter by ownership, sale, physical, phantom,
  temporary or distance, sort the results, then inspect an object, zoom to
  it or copy its UUID.
- **A particle editor**: Build › Edit particles shapes an effect on the
  selected prim, live, then puts the matching script into it or copies it,
  with no `llParticleSystem` written by hand.
- **Animation explorer**: World › Animation explorer shows which object or
  resident plays an animation on you, previews it on a stand-in avatar, and
  stops it, revokes the object's permissions or blocks it for good.
- **One Import window** for meshes, textures, materials, sounds and animations
  ([details](IMPORTS.md)), with an editor for each type: sounds show their
  waveform and can be trimmed, split and made louder or quieter.

## An interface made for today

- **Flat, calm and readable**: glass island bars, a notification center with
  history you can clear (finished script menus no longer pile up in it), the
  Inter font throughout and a redesigned performance window.
- **Borderless fullscreen**: Alt+Enter fills the screen without a title bar
  or borders, at once and without a restart, and gives the window back
  exactly as it was (Preferences › Graphics).
- **In fifteen languages with seventeen regional catalogues** (American, British and Australian English, French, Japanese, German, Spanish,
  Italian, Brazilian and European Portuguese, Polish, Russian, Ukrainian,
  Turkish, Norwegian Bokmål, Simplified and Traditional Chinese): the interface follows
  your system language or your choice, applied at once. Japanese uses Second
  Life's official Japanese terms (インベントリ, 区画, フレンド…), Japanese
  interface fonts and Japanese dates ([details](FIRST_STEPS.md#language)).
- **Conversations made for today**: a Contacts tab, conversations you can
  reorder, group pictures, and nearby chat as cards with the speaker's
  picture. Unread conversations flash softly, three dots bounce on the
  picture of a resident typing to you, and an item
  someone gives you appears as a card in their conversation, like the L$ they
  pay you and the L$ you pay them, with the message. A thumbnail per
  open conversation waits beside the chat bar with its unread count, and
  nearby chat can also rise in bubbles above the speakers' heads (off by
  default).
- **Give by dropping**: drop inventory on a conversation, a profile or the
  resident's avatar in the world to give it.
- **Conversations in their own windows**: pop a conversation out, or drag it
  out of the list; nearby chat can live in its own window too. The
  Conversations button flashes when something new arrives, and a right click
  keeps it quiet for nearby chat.
- **Links that show what they point to**: pictures from Gyazo, Flickr,
  Imgur, Lightshot and Reddit pages, Bluesky and X posts, and your own cloud
  or gallery (Nextcloud, Immich…) once listed in Preferences › Chat; short
  videos and a YouTube player that play in the conversation, keeping each
  video's shape and your volume; animated WebP that move like GIFs; and
  `secondlife:///` links shown as names and places in chat, dialogs and
  notifications.
- **Write with ease**: a spell checker with suggestions in the chat bars,
  conversations and notecards, auto-replace (`brb`…) if you like, `@` to
  mention someone in the conversation, names completed as you type, and `/`
  in nearby chat to find and play a gesture. Shift+Enter starts a new
  line, and pasted paragraphs keep their shape; the chat's keys can be
  changed in Preferences › Controls › Shortcuts. Arabic and Hebrew read right
  to left, in name tags, bubbles, floating text and conversations. A long
  IM goes out as several messages instead of being cut off.
- **Messages that matter, in front of you**: a message an estate manager
  sends to the region shows as a card in the middle of the screen, like a
  friendship offer, and a group notice shows its group, its insignia and
  its attachment, ready to save.
- **Script errors where you look**: your own objects' errors show in red in
  the nearby chat instead of popping a window, and can also go to a chat
  channel for your logger script.
- **People first**: if you like, what objects, scripts and the viewer say
  shrinks to one small row, so people's messages stand out.
- **GIFs in the conversation**: a GIF picker next to the emoji button, with
  GIPHY and KLIPY. It appears once you add your own free key in
  Preferences › Chat › GIF.
- **Quiet objects, if you like**: messages that do not come from a person can
  take one small line with an icon, and no longer ping you.
- **Emoji at your fingertips**: a keyboard-friendly picker with shortcodes
  like `:heart:`, and Windows Alt codes in every text field. Ctrl+Up brings
  back what you sent, per conversation.
- **Your choice, window by window**: every redesigned window keeps its
  Legacy layout one click away in Preferences › Aurora (bars, people,
  chat lines, inventory, places, search, About Land, Region / Estate, photos,
  controls and more).
- **Arrange it your way**: customizable top, bottom, left and right toolbars,
  favourites in a menu, row or dock, and windows that move over the whole
  screen. The Legacy Viewer's toolbar buttons are all there: Quick
  preferences, a built-in web browser on a home page you choose, the voice
  controls, Statistics, Picks, Beacons, Save photo to disk and Show Friends
  Only, each one lit while its window is open.
- **Right-click menus that do it all**: Inspect an avatar, Derender and the
  asset blacklist, invite to a group, add to a contact set, block particles,
  give a calling card, and the object menus' entries working as you expect.
  Arrange the menus of objects, land, avatars, attachments and HUDs yourself.
- **A quick library** (`Ctrl+Space`): textures, PBR materials, objects, animations,
  sounds, notecards, landmarks and scripts from `#Aurora/Aurora Library`, with
  search, folders, favourites and recent use. Check several actual item types
  at once; folder names are only conventions. Objects can be dragged into the
  world to rez, while documents and media use their native editors and players.
- **Notecards in Markdown**: read them formatted, or edit the source beside a
  live preview, with LSL colouring for the code you share.
- **An inventory that grows with you**: the familiar tree at its usual size;
  widen it and it becomes an explorer with a folder column, details and
  filter chips, with columns you resize and choose. Coloured icons by item
  type, and a CMT button that shows your rights, the next owner's, or both.
  A second inventory window opens beside the first to sort between faraway
  folders, and folders opened in their own window get the same layout. The
  Recent tab can cover a set period, such as the last week. Hover an item to
  preview its picture, and build an advanced search from visual rules
  ("objects or scripts, but not no-copy ones"), saved for later, or ask for
  items similar to one. Give a folder a colour of your own, seen by you
  only.
- **Outfits at hand**: the outfit menu on the outfit folders, and a
  double-click in the inventory to put something on or take it off. Group
  your outfits in folders right from Appearance, in the list and the
  gallery. Drag your tattoo, alpha or universal layers into the order you
  want, and see (and remove) what a script attached to you for a while.
  Pick several items in an outfit or in Worn with Ctrl- and Shift-click and
  wear, add or take them off at once; Remove from current outfit works on
  any folder, a demo or a delivery as well as a saved outfit. Back an
  outfit up to a JSON file and restore it later, even when some of its
  items are gone, and cut, copy and paste in Appearance with Ctrl+X, Ctrl+C
  and Ctrl+V.
- **One search for everything**: type once and residents, places, events,
  groups and classifieds come back together, with type chips, filters on
  one line and the details beside the results.
- **Places with a preview**: favourites, landmarks and history in one list,
  with parcel snapshots, a star to add a favourite and, widened, folders and
  a preview of the selected place. Hold the back arrow of the top bar to
  list every place of the session and go back in one click, and log in
  straight at a favourite landmark from the login screen's Start menu.
- **People and places at a glance**: redesigned resident and group profiles,
  a People window for friends, groups, contact sets, recent and blocked
  residents, and a world map with floating controls. Wear a group title
  chosen by region, and find your experiences and what their scripts did
  in Me › Experiences.
- **Name tags your way**: show or hide your own tag, your friends' and other
  residents' separately, or show them for a few seconds before they fade.
  Your friends' plates take the friends' colour, so they stand out in a
  crowd.
- **Windows that get out of the way**: double-click a window's title to
  collapse it into a movable bar, then restore it with its size and content.
  Hold Alt while dragging to attach windows together; Alt+Shift+U hides or
  restores the interface, Alt+Shift+H or Alt+Shift+C the HUDs, and the bars
  hide automatically in mouselook.
- **Ready for your keyboard**: movement keys adapt to the keyboard layout on
  first launch (WASD or ZQSD), and letter shortcuts use the key that carries
  their letter (M is M on AZERTY too). The Legacy Viewer's menu shortcuts
  work too (Ctrl+O, Ctrl+Shift+F, H on a build selection…). Search
  Preferences › Shortcuts by action, category or key. On the Mac, Command works as Control and
  shortcuts read ⌘ ⌥ ⇧, as macOS users expect. A gamepad's buttons,
  triggers and sticks are assigned by simply pressing them, and the flycam
  gets its own zoom controls.
- **Find commands from the keyboard**: Ctrl+Shift+P opens Quick Find,
  enabled by default. Search menu commands, toolbar actions, Favorites and
  Landmarks, Preferences pages, and sky, water and day-cycle presets, or any
  setting of Preferences, and change it right there. A few letters in order
  are enough (`drdist`), other words people use find it too (`hotkeys`), and
  what you use often comes first. It calculates too: type `1+1` or
  `sqrt(2)*3`, and Enter copies the result. It keeps timers: `t 20s`, `t 5m tea`
  or `t 20:20` (minutes and seconds; `t 20` is 20 minutes) starts one, `t` alone
  lists those that run with their time left, and Enter stops one. A timer ends
  with a sound, a notice under the bell and, when the viewer is in the
  background, your system's notification if Preferences allow those
  (Windows and Linux). Closing the viewer ends its timers. The `?` in its
  field, or `?` typed alone, shows examples of all of this to try, and its keys.
  Change
  its shortcut or turn the shortcut off in Preferences › Shortcuts › Windows, and give
  it an opacity of its own in Preferences › Appearance › Skin. The toggle in
  its field shows the menus under it, to browse them. Without a keyboard
  (a touch screen), use its button, right after Search in the bottom bar.
- **Copy what you need**: click a name in a profile to copy it, select and
  copy the text of a greyed-out field (a no-modify object's name, a
  parcel's media address), and copy an outfit's item names and creator
  credits.
- **Made for every eye**: an Accessibility page gathers the settings that
  help (interface scale, text size up to twice the normal size, reduce
  motion, sounds…), with a button on the login screen. A high-contrast palette, a setting that turns off the glass, the OpenDyslexic font, and
  volume sliders that follow your ear are a click away, and the chat can
  have a text size of its own.
- **Your colours**: pick the accent, window background and text colours in
  Preferences; Aurora keeps them readable.
- **A clock in the bars**, with your local time and its zone, and a balance
  you can hide when you stream or share your screen (right click on it).
- **A clean way out**: on closing, a dialog over a blurred background offers
  Quit, Log out (back to the login screen) and Cancel. Esc cancels; the
  viewer waits for the logout before closing.
- **Updates in one click**: at launch Aurora offers the new version,
  downloads it in the background, checks it against its published hash,
  installs it and restarts your session, and rolls back if anything goes
  wrong. Before you agree, it tells you whether your cache and settings are
  kept. On macOS it shows the new release instead
  ([details](UPDATES.md)).
- **Maps that read at a glance**: a mini-map that draws buildings as the ground
  they cover, and a globe for the world map.
- **About Land in three pages**, and a main menu you can rearrange. Click the
  heading of one of its sub-menus to keep it open as a small window.
- **Double-click to walk, run or teleport**, and content-rating controls for
  places and teleport offers.
- **For the curious**: debug overlays, and a resource monitor that shows where
  every millisecond, megabyte and kilobit goes.

<img src="screenshots/performance.webp" alt="The resource monitor: processor, graphics card, memory, network and disk, with the frame time split by task" />

[How to arrange the interface](INTERFACE.md).

## Only in Aurora

- <img src="readme/pill-experimental.svg" alt="Experimental" height="18" align="absmiddle"> **Immersive sound**: world sounds muffled behind walls, hills
  and inside closed boxes, heard in front, behind, above or below with
  headphones (HRTF), and given the reverb of the place around you, changing
  as you walk through a door. Each part has its own switch in Preferences ›
  Sound; HRTF and reverb are off by default.
- <img src="readme/pill-experimental.svg" alt="Experimental" height="18" align="absmiddle"> **VR headset viewing**: look around the world in stereo with an
  OpenXR headset, tested on Windows and Linux (the macOS path awaits its
  first headset), from your avatar's
  eyes or the desktop camera. Viewing only: exit with Esc to chat, build or
  move ([setup and limits](VR.md)).
- **Portals to walk through**: open a portal to a place, drop a landmark
  into the world, or drag a place there from Favorites, Places, the teleport
  history or search results, and walk, run or fly through it to teleport.
  A portal opens where you may build, like rezzing an object, and only you
  see it; a portal that opens on you never pulls you in. The way back opens
  behind you when you arrive.
- <img src="readme/pill-experimental.svg" alt="Experimental" height="18" align="absmiddle"> **VTuber mode**: your webcam moves your avatar's face,
  head, arms, hands and mouth, alone in Avatar Studio or where you are in the
  world, sitting, walking or dancing as usual. On Windows its picture goes to OBS,
  Discord and others as a webcam of its own (through OBS Studio's virtual
  camera). Reading a webcam is for Windows too. Each part of the head and body (eyes, eyelids, mouth, arms, hands,
  fingers, shoulders, spine) can be switched off and has its own smoothness;
  the eyes can also stay on the camera. A webcam that slows down in dim light
  can be kept at full speed, when it has that setting.
  The webcam is read on your PC and its picture is sent nowhere; it is shown in
  the VTuber window until you turn the preview off, so turn it off before you
  share your screen;
  other residents don't see the movement. A tracking app or a phone can
  drive the avatar instead (VMC protocol).
- **Instruments for your vehicles**: the wolf menu's Vehicles entry puts
  boating, flying or driving instruments over the world (wind, depth,
  horizon, altitude, lap timer, vehicle radar, next region…), each moved,
  resized and hidden on its own.
- **Just your parcel, if you like**: hide what stands outside the current
  parcel, everywhere or only on the parcels you list, with exceptions that
  stay visible and options for neighbouring parcels of the same owner or
  group.
- **Immersive mode**: the whole interface hidden but the chat, for photos,
  events or simply enjoying the world; faint buttons bring back the name
  tags, hide your HUDs too, or leave the mode.
- **Aurora team and Linden Lab marks**: their name tags, lists, chat lines
  and profiles show who works on Aurora and who works at Linden Lab.
- **Link safety check**: web links in chat and profiles are marked trusted,
  unknown or dangerous, judged locally with nothing sent anywhere.
- **Parcel permissions at a glance**: the icons show everything, green for
  allowed and red for forbidden, instead of the restrictions only.
- **HUDs you can move and resize**: Ctrl + drag moves a HUD without opening
  the build tools, and scrolling with the same key resizes it — even a
  no-modify one. Sizes are remembered ([details](AVATAR.md#huds)).
- **Faces in the conversation**: local chat bubbles show the speaker's
  profile picture.
- **Quiet from far-away objects**: one switch in Preferences › Privacy hides
  the messages of objects outside your region, or outside your parcel. Your
  own objects always get through, your friends' too if you wish.
- **A password that stays safe**: the remembered password is kept in Windows
  Credential Manager, as a hash only.
- **Try it without an account**: an offline demo mode simulates a server
  locally, with no grid connection.
- **Just for fun**: name tags that jiggle like jelly under the pointer, and a
  click combo counter that bursts into northern lights. Both off by default,
  in Preferences › Just for fun.

## Open

- **Free software (GPLv3)**, a new codebase in Rust, not a fork; the parts
  ported from the Second Life viewer and Firestorm are credited in
  [NOTICE.md](../NOTICE.md).
- **Windows, Linux and macOS**: every release has a Linux build
  ([install guide](LINUX.md)), with its sound through PulseAudio or
  PipeWire, the desktop's notifications, the keyboard layout read from the
  desktop, the resource monitor and web pages from a Legacy Viewer install's
  plugins, and a macOS application for
  Apple Silicon, drawn through Metal, with web pages and video in the world
  ([install guide](MACOS.md)).

## Under the hood

**What it is**

- A Second Life viewer written in Rust; it is not a fork of an existing
  viewer's codebase, but many parts are Rust ports of the Second Life viewer
  and the Legacy Viewer, credited file by file in [NOTICE.md](../NOTICE.md).
- It speaks the same protocol as the Legacy Viewer (same messages, capabilities,
  request rates and defaults), so the servers see a well-behaved, familiar
  client.
- Open source (GPLv3), with credit to the Linden / Firestorm code
  it ports logic from (see [NOTICE.md](../NOTICE.md)).

**Rendering engine**

- Vulkan (through wgpu) instead of OpenGL.
- The GPU does the heavy lifting: it decides what is visible (culling in
  compute shaders) and builds its own draw lists.
- Bindless textures and multi-draw-indirect let thousands of objects be
  drawn in a handful of calls.
- A dedicated render thread draws frame N while the main thread already
  prepares frame N+1.
- Texture and mesh decoding runs on background threads and writes straight
  into GPU staging memory, so arriving in a busy region doesn't freeze the
  picture.
- Textures are kept BC7-compressed in video memory when that leaves them
  visually intact (each one is checked), about half the texture memory
  overall.
- The JPEG 2000 decoder and the BC7 encoder are Aurora's own, in Rust. The
  disk keeps what the decoder read of each texture, which it takes up again
  several times faster than the file.
- Same look as the Legacy Viewer: PBR and legacy materials, EEP sky, shadows,
  reflection probes, mirrors, water, glow and particles, checked side by
  side on the main grid.
- Then modern screen-space techniques on top: GTAO ambient occlusion
  (XeGTAO) with bent-normal specular occlusion, contact shadows, specular
  anti-aliasing, coverage-preserving mips for cut-out textures and
  per-vertex MikkTSpace tangents.

## Not there yet

- Depth exports and 360° snapshots.
- Automatic updates on macOS (the viewer points to the new release).

Voice is WebRTC only; Vivox is not supported.

**Waiting for a check on the grid**

Voice calls, photo uploads, environment saving and several group / region
operations are implemented and tested in the offline demo, but still need
end-to-end validation on the main grid. The team's plan (the AV project on It's a Plan)
distinguishes completed work from features awaiting that validation.

**Planned**

- Frame Generation out of its experimental stage (Preferences › Graphics ›
  Image, Vulkan).
- Compression for the textures that fast BC7 encoding would harm (they
  stay uncompressed).
- The water effects out of their experimental stage.
- Immersive sound out of its experimental stage.
- VR beyond viewing: controllers, menus and moving around in the headset.

The detailed list of what is done, in progress and to do is the team's plan,
the AV project on It's a Plan; tasks archived at releases before it are in
[docs/TASKS_ARCHIVE.md](TASKS_ARCHIVE.md).
