<div align="center">

<a href="https://auroraviewer.com"><img src="docs/readme/hero.webp" alt="Aurora Viewer. Rediscover Second Life." width="838"></a>

<a href="https://github.com/Aurora-Viewer/Aurora-Viewer/releases/latest"><img src="https://img.shields.io/github/v/release/Aurora-Viewer/Aurora-Viewer?label=Stable&amp;labelColor=1B1E26&amp;color=8B5CF6&amp;style=flat-square" alt="Latest stable version" height="20"></a>
<a href="https://github.com/Aurora-Viewer/Aurora-Viewer/releases"><img src="https://img.shields.io/github/v/release/Aurora-Viewer/Aurora-Viewer?include_prereleases&amp;filter=*-beta*&amp;label=Beta&amp;labelColor=1B1E26&amp;color=5EEAD4&amp;style=flat-square" alt="Latest beta version" height="20"></a>
<a href="LICENSE"><img src="https://img.shields.io/github/license/Aurora-Viewer/Aurora-Viewer?label=License&amp;labelColor=1B1E26&amp;color=4F46E5&amp;style=flat-square" alt="License: GPLv3" height="20"></a>
<a href="https://github.com/Aurora-Viewer/Aurora-Viewer/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/Aurora-Viewer/Aurora-Viewer/ci.yml?branch=main&amp;label=CI&amp;labelColor=1B1E26&amp;style=flat-square" alt="CI of the main branch" height="20"></a>
<a href="https://auroraviewer.com/download/"><img src="docs/readme/badge-platforms.svg" alt="Windows, Linux and macOS (experimental)" title="Windows 10 / 11, Linux (x86-64), macOS on Apple Silicon (experimental)" height="20"></a>

<a href="https://auroraviewer.com/download/"><img src="docs/readme/button-download.svg" alt="Download" height="40"></a>&nbsp;
<a href="https://github.com/Aurora-Viewer/Aurora-Viewer/wiki/DLSS#the-dlss-compilerupdater"><img src="docs/readme/button-download-dlss.svg" alt="Download (DLSS)" title="NVIDIA DLSS: a script builds your own viewer, on Windows or Linux" height="40"></a>&nbsp;
<a href="https://auroraviewer.com"><img src="docs/readme/button-website.svg" alt="Website" height="40"></a>&nbsp;
<a href="https://github.com/Aurora-Viewer/Aurora-Viewer/wiki"><img src="docs/readme/button-wiki.svg" alt="Wiki" height="40"></a>&nbsp;
<a href="https://discord.gg/TK4nbMGmKt"><img src="docs/readme/button-discord.svg" alt="Discord" height="40"></a>

**A free, open-source viewer for Second Life, written in Rust.**<br>
Smooth in busy places, modern to look at, and it works the way you already know.

<a href="https://auroraviewer.com/features/#photo"><img src="docs/readme/card-photo.webp" alt="A camera in your hands: autofocus on faces, real depth of field, live filters." width="414"></a>
<a href="https://auroraviewer.com/news/2026-12-18-aurora-0-9-15/"><img src="docs/readme/card-world.webp" alt="A living world: northern lights, deep snow, a sea that follows the wind." width="414"></a><br>
<a href="https://auroraviewer.com/features/#yours"><img src="docs/readme/card-interface.webp" alt="An interface made for today. Prefer the one you know? One click brings it back." width="414"></a>
<a href="https://auroraviewer.com/features/#create"><img src="docs/readme/card-create.webp" alt="Create before you upload: your Blender or Maya mesh, live, with nothing uploaded." width="414"></a>

<br>
<table>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/screenshots/conversations.webp" alt="The Conversations window: a private chat with bubbles and a teleport offer as a card"><br>
      <b>Conversations</b> like a messenger: bubbles, pictures, and teleport offers or gifts right in the thread.
    </td>
    <td width="50%" valign="top">
      <img src="docs/screenshots/notification-center.webp" alt="The notification center unrolled from the bell, with a teleport offer and a simulator notice"><br>
      <b>A notification center</b> that unrolls from the bell, with the history of everything you missed.
    </td>
  </tr>
  <tr>
    <td valign="top">
      <img src="docs/screenshots/inventory.webp" alt="The inventory widened into an explorer, with folders, item rights and a detail pane"><br>
      <b>An inventory</b> that widens into an explorer: folders, details, filters and each item's rights at a glance.
    </td>
    <td valign="top">
      <img src="docs/screenshots/places.webp" alt="The Places window: landmarks and visited places in one list, with a preview of the selected place"><br>
      <b>Places</b>: favourites, landmarks and history in one list, with a preview of each place.
    </td>
  </tr>
  <tr>
    <td valign="top">
      <img src="docs/screenshots/search.webp" alt="The Search window: one field, type chips, rating filters and the details beside the results"><br>
      <b>One search</b> for residents, places, events, groups and classifieds, with the details beside the results.
    </td>
    <td valign="top">
      <img src="docs/screenshots/performance.webp" alt="The resource monitor: processor, graphics card, memory, network and disk, with the frame time split by task"><br>
      <b>A resource monitor</b> that shows where every millisecond, megabyte and kilobit goes.
    </td>
  </tr>
</table>
</details>


Aurora Viewer is a Second Life client written in Rust, with a modern GPU
renderer (wgpu on Vulkan) and a clean, flat interface. It is a new codebase,
not a fork: many of its parts are Rust ports of code from the Second Life
viewer and Firestorm, credited file by file ([NOTICE.md](NOTICE.md)). It follows the
behaviour of the Legacy Viewer — same protocol, same rules, same defaults —
while rethinking the user interface.

> **Status:** early development (0.x). Usable for exploring, chatting and
> testing. Some implemented features still await live-grid validation — they sit
> in the Grid check column of the team's plan (the AV project on It's a Plan).

## Why Aurora

<table>
  <tr>
    <td width="25%" align="center" valign="top">
      <h3>Multi-core</h3>
      the work shared across your processor while the graphics card draws
    </td>
    <td width="25%" align="center" valign="top">
      <h3>≈ ½</h3>
      the video memory for the same textures
    </td>
    <td width="25%" align="center" valign="top">
      <h3>Instant</h3>
      teleports within a region, with no loading screen
    </td>
    <td width="25%" align="center" valign="top">
      <h3>Vulkan</h3>
      a renderer built for today's graphics cards
    </td>
  </tr>
</table>

### New in 0.9.15 <img src="docs/readme/pill-new.svg" alt="New" height="18" align="absmiddle">

<table>
  <tr>
    <td width="50%" valign="top">
      <h3>Steadier and faster</h3>
      More than 360 fixes, with fewer crashes and graphics card losses, and
      more than 50 changes made only for speed: cheaper foliage and
      transparent faces, textures decoded about 2.5 times faster with
      <a href="https://github.com/AlchemyViewer/pnj2k">pnj2k</a>, and a much
      shorter first start.
    </td>
    <td width="50%" valign="top">
      <h3>A living sea, snow and far terrain</h3>
      The sea of Enhanced water (experimental) follows the wind, snow
      settles as fresh powder and keeps footprints, and Far terrain
      (experimental) takes the land to the horizon. Objects fade in and out
      instead of popping.
    </td>
  </tr>
  <tr>
    <td valign="top">
      <h3>New maps and windows</h3>
      A mini-map that draws buildings as the ground they cover, a globe for
      the world map, About Land in three pages, one Import window for
      meshes, textures, materials, sounds and animations, vehicle
      instruments and a new login screen.
    </td>
    <td valign="top">
      <h3>For every graphics card</h3>
      FSR Frame Generation on Windows and Linux (experimental), Apple MetalFX
      on Macs, lighter shaders on integrated graphics. On Windows, the
      <a href="docs/DLSS.md#the-dlss-compilerupdater-windows">DLSS Compiler/Updater</a>
      builds your own viewer with NVIDIA DLSS.
    </td>
  </tr>
</table>

Items marked <img src="docs/readme/pill-soon.svg" alt="Soon" height="18" align="absmiddle">
are planned or in progress: they are not in the viewer yet.

### Fast, and smooth

- **Built for every core.** The work is shared across your processor: while
  the render thread draws one frame, the main thread prepares the next, and
  the big loops of a frame are split between helper threads
  ([who does what](#performance)).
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

### A sharper, richer picture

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
- **HDR, or the older look**: the Legacy Viewer's HDR and Emissive switch,
  on by default, in Preferences › Graphics › Image.
- **A real night sky**: the 8,920 stars you can see with the naked eye, in
  their true places and colours, and the Milky Way, turning with the
  region's day and following today's season. Choose where on Earth you look
  up from (Paris, Tokyo, Sydney… or your own latitude) and how bright the
  stars shine, in Preferences or Personal Lighting; the Legacy Viewer's
  random stars stay one click away.

### The Second Life you know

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
- **Sound Explorer**: find which object plays a sound, preview it, stop it or
  block it.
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
  turning it off releases every restriction at once ([details](docs/RLVA.md)).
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

### A photo mode like a real camera

<img width="1920" height="1025" alt="The photo viewfinder: rule of thirds, the autofocus point locked on an avatar's face, the camera pad, the focal ring and the exposure readouts" src="docs/screenshots/viewfinder.webp" />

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
- **Up to 8K**: 4K by default, in PNG, JPEG or BMP, to disk, inventory or the
  profile feed ([how to use it](#photos)).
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
- **Freeze the world**: every avatar, animation and moving thing holds still
  while your camera stays free, to line up the perfect angle on a pose.
- **Camera presets**: save a whole shot by name and bring it back in one
  click: where the camera stands (held by your avatar, at a place, or
  following an object), the lens, the filters and the light.
- **Quiet photos**: like the Second Life viewer, the shutter is heard around you
  and your avatar plays the snapshot animation; one switch keeps both quiet.
- **Isolate your subject**: your avatar alone, or the avatars and objects you
  click, on a transparent background: a PNG ready for a poster or a profile,
  with soft hair and glass kept partly transparent.
- **Filters and effects, live**: the Legacy Viewer's 30 photo filters, 36 of
  Aurora's own (film grain, teal and orange, instant photo, halation, chromatic
  aberration, cinema bars, VHS, glitch, oil paint, sketch…) and your own `.cube`
  LUTs from Lightroom, DaVinci Resolve or Photoshop. Stack up to six, each with
  its strength and its own sliders, and compare before / after with a line you
  drag. Some read the scene's depth: a haze that grows with distance, a true 3D
  miniature, a blurred background, the subject standing out. What you see in
  the viewfinder is what the photo gets, at full resolution.

<img width="1600" height="900" alt="The photo mode's filter panel: three effects stacked (silver black and white, old lens, glitch), the glitch's sliders, and the Aurora tab with its sections" src="docs/screenshots/photo-looks.webp" />

### Creator tools

- **LiveMesh**: see your Blender or Maya mesh in the viewer while you edit it, with
  nothing uploaded. Rigged meshes follow your own avatar, with their weights,
  shape keys and materials; static meshes and linksets become local objects
  you can place on the ground, move, rotate, resize, attach to your body or
  HUD and detach. The Blender plug-in ships with the viewer and installs
  itself, with an SL / Bento starter rig, rigging tools and an import with
  its LODs prepared ([details](docs/BLENDER_LIVE.md)). Preview an animation
  on a saved local model, to see Bento tails and wings move. Textures in
  Blender 3.x colour spaces sync, and accessories rigged to an Avastar body
  dev kit sit where an upload puts them.
- **A poser for photos**: pose yourself, your own animesh, or nearby avatars
  who agree to it, joint by joint: body, face, hands, other bones and
  physics, with a Left / Right / Mirror side choice, a finger grid and
  whole-pose actions. Save poses to a library, export them as BVH or import
  them as an animation, with Ctrl+Z / Ctrl+Y as you go. The pose is seen by
  you only ([details](docs/POSER.md)).
- **An IK workbench**: pose your own skeleton bone by bone, with IK chains,
  limb holds and animation layers, as a base for the animation creator
  ([details](docs/IK_EDIT.md)).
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

### An interface made for today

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
  interface fonts and Japanese dates ([details](#language)).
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
  and Ctrl+V. Duplicate an outfit with copies of its items, not links to
  the same ones, so editing the new outfit leaves the first as it was.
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
  ([details](docs/UPDATES.md)).

### Only in Aurora

- <img src="docs/readme/pill-experimental.svg" alt="Experimental" height="18" align="absmiddle"> **Immersive sound**: world sounds muffled behind walls, hills
  and inside closed boxes, heard in front, behind, above or below with
  headphones (HRTF), and given the reverb of the place around you, changing
  as you walk through a door. Each part has its own switch in Preferences ›
  Sound; HRTF and reverb are off by default.
- <img src="docs/readme/pill-experimental.svg" alt="Experimental" height="18" align="absmiddle"> **VR headset viewing**: look around the world in stereo with an
  OpenXR headset, tested on Windows and Linux (the macOS path awaits its
  first headset), from your avatar's
  eyes or the desktop camera. Viewing only: exit with Esc to chat, build or
  move ([setup and limits](docs/VR.md)).
- **Portals to walk through**: open a portal to a place, drop a landmark
  into the world, or drag a place there from Favorites, Places, the teleport
  history or search results, and walk, run or fly through it to teleport.
  A portal opens where you may build, like rezzing an object, and only you
  see it; a portal that opens on you never pulls you in. The way back opens
  behind you when you arrive.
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
  no-modify one. Sizes are remembered ([details](#huds)).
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

### Open

- **Free software (GPLv3)**, a new codebase in Rust, not a fork; the parts
  ported from the Second Life viewer and Firestorm are credited in
  [NOTICE.md](NOTICE.md).
- **Windows, Linux and macOS**: every release has a Linux build
  ([install guide](docs/LINUX.md)), with its sound through PulseAudio or
  PipeWire, the desktop's notifications, the keyboard layout read from the
  desktop, the resource monitor and web pages from a Legacy Viewer install's
  plugins, and a macOS application for
  Apple Silicon, drawn through Metal, with web pages and video in the world
  ([install guide](docs/MACOS.md)).

## Performance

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

## What works today

- **Rendering** — wgpu / Vulkan, bindless textures, multi-draw-indirect,
  PBR and legacy materials, shadows, GTAO ambient occlusion with specular
  occlusion, sun contact shadows, specular anti-aliasing, reflection probes,
  water, glow, particles, rainbows, 22° halos and depth of field;
  ray-traced sun and local light shadows and indirect light (the Deluxe
  (RT) graphics level, on the cards with ray queries; the shadow maps
  elsewhere); screen-space indirect light,
  GPU occlusion, enhanced water effects and ray-traced indirect light and
  reflections (all experimental),
  graphics presets and per-section resets; headset viewing
  through OpenXR (experimental, view only).
- **Avatars** — skeleton and Bento animations blended like the Legacy Viewer,
  server bakes, rigged mesh, complexity limits, impostors and look-at;
  a shape editor with textured mesh previews, skin, hair, eyes, tattoo,
  alpha, universal and clothing editors with a local preview, manual and
  automatic hover height, Quickjump, rebake, skeleton reset and animation
  controls; gestures with
  playback, editing, chat triggers and shortcuts; mouselook zoom on the
  right button, a free cursor with Alt, custom crosshairs and script controls
  for weapons and HUDs; an Animation explorer; a built-in AO with swimming
  and water walking.
- **[LiveMesh](docs/BLENDER_LIVE.md)** — an optional Blender 2.93+
  plug-in previews geometry, weight and shape-key edits through a local
  connection, without uploading assets. Rigged meshes follow your avatar;
  static objects and linksets can be placed in the world, edited, or attached
  to the body/HUD.
- **Posing** — a [poser](docs/POSER.md) for yourself, your animesh and
  consenting nearby avatars, with a pose library, BVH export and animation
  import; an [IK workbench](docs/IK_EDIT.md) for local skeleton posing.
- **World** — prims, sculpts, mesh with LOD, classic and PBR terrain, EEP environment,
  sky, water and day-cycle editors, experience environments, world sounds
  with occlusion, headphone HRTF and room reverb (experimental), parcel
  music and media
  on prims, with Aurora's media plugins pack, downloaded once you agree; an area search
  for the objects rezzed around you, with filters and sortable results;
  a Sound Explorer with local previews, source camera and sound blocking;
  walk-through portals of your own, with a way back and protection against
  a portal opening on top of you;
  parcel content isolation, a grid status window, and a live particle
  editor; OpenSim grids and the Hypergrid, with a grid manager, avatars
  baked by the viewer where the grid does not bake, large regions, and
  grids without AIS.
- **Photos and camera** — a full-screen viewfinder with face autofocus, lens
  rings, focus peaking, a live histogram, exposure lock and a self-timer;
  group focus, HUDs and the poser in the viewfinder; snapshots up to 8K to
  disk, inventory or the profile feed; isolation of your avatar or chosen subjects on a
  transparent background; 66 stackable filters and effects with their own
  sliders, and your `.cube` LUTs; camera presets, a frozen world, quiet
  snapshots; depth of field, a maximum-quality photo mode with 8× MSAA,
  temporary lighting controls, keyboard free camera and a combined camera /
  movement Controls window.
- **Social** — local chat as cards or classic lines, messenger-style IMs and
  group conversations with a Contacts tab, resident profiles, the People
  window, contact sets, blocking, notifications
  with history and friend/IM alerts, region messages in the middle of the
  screen, group notices with their insignia and attachment, inventory offers
  and L$ payments in the conversation,
  a filter for object messages from elsewhere, conversations popped out into
  their own windows, conversation thumbnails beside the chat bar, optional
  chat bubbles above heads, picture, post and video link previews, a GIF
  picker (your own GIPHY / KLIPY key), a spell checker, auto-replace,
  `@` mentions and name and gesture completion, and optional compact lines
  for automated messages; searchable conversation
  history kept on disk per account and grid in the Legacy Viewer's text
  format, imported from the Legacy Viewer and the other approved viewers
  that write it, and offline messages.
- **Voice** — nearby WebRTC voice, one-to-one, group and conference calls,
  invitations, adding participants and per-participant call volume; echo
  cancellation, automatic gain and noise suppression on the microphone.
- **Groups** — creation, invitations, notices, roles, abilities, member
  moderation, bans, land contributions, L$ accounts and experiences.
- **Land and regions** — redesigned About Land, land purchasing, landmarks,
  the complete Region / Estate window (Aurora or classic eight tabs) with
  Top scripts / Top colliders, parcel script information, parcel / region
  environments, experience permission prompts and region restart alerts.
- **Inventory and commerce** — Aurora's inventory window (tree, explorer and
  details) or the Legacy one, fetched whole in the background at login, a
  second inventory window, resizable columns, advanced searches from visual
  rules and saved searches, picture previews on hover, giving by dropping on a
  profile or an avatar, copying or wearing an object's contents, inventory
  tools, folder colours, outfit backups to JSON, dedicated Marketplace and
  listings windows, compact import launcher and per-type editors; sound
  waveform previews, trimming, gain and splitting.
- **Interface** — in fifteen languages, flat Aurora theme, Inter font, Tabler icons, glass island bars,
  customizable toolbars on all four edges and a rearrangeable main menu, classic layout options, Aurora
  search and Places windows, mini-map, world map, preferences and debug
  overlays; an immersive mode that keeps only the chat; Aurora team and
  Linden Lab marks; double-click walk / run / teleport and content-rating controls
  for places and teleport offers; an Accessibility page, a high-contrast
  palette, a setting that turns off the glass, custom interface colours, text up to twice the size and the
  OpenDyslexic font.
- **Updates in place** (Windows and Linux) — release checks, cancellable
  verified downloads, installation and restart with rollback. The prompt
  explains whether cache and settings will be preserved, migrated or reset.

Voice calls, photo uploads, environment saving and several group / region
operations are implemented and tested in the offline demo, but still need
end-to-end validation on the main grid. The team's plan (the AV project on It's a Plan)
distinguishes completed work from features awaiting that validation.


## Roadmap

**Not there yet**

- Depth exports and 360° snapshots.
- Automatic updates on macOS (the viewer points to the new release).

Voice is WebRTC only; Vivox is not supported.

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
[docs/TASKS_ARCHIVE.md](docs/TASKS_ARCHIVE.md).

## Using Aurora

### Accounts and login

The login screen shows your saved accounts as cards, each with its grid, its
start location and a picture of the last place you visited. Click a card (or
press Enter) to connect: a short password prompt appears only when needed,
then the MFA code if the grid asks for it. Left / Right, the wheel or a
horizontal drag browse more than three accounts. With no saved account, the
full login form appears directly; afterwards **Add account** opens it.

Logging in again right after a logout or a crash no longer hangs: the grid
needs a moment to end the previous session, so the login button counts down
the few seconds left (Esc cancels), then connects by itself. Other accounts
never wait.

**Manage** lists the accounts with a search: forget a password or a 2FA
authorization, remove an account, or drag the rows to reorder the cards. Each
account and grid keeps its own password (a hash in Windows Credential
Manager) and, when you tick it, a 30-day MFA authorization.

### Language

The viewer ships American, British and Australian English, French, Japanese (日本語), Simplified Chinese
(简体中文), Traditional Chinese (繁體中文), Russian (Русский), German (Deutsch),
Brazilian Portuguese (Português (Brasil)), Spanish (Español), Italian
(Italiano), Polish (Polski), Turkish (Türkçe), European Portuguese (Português
(Portugal)), Norwegian Bokmål (Norsk bokmål) and Ukrainian (Українська). It
detects the system language
by default. A choice saved in Preferences applies at once. English (US),
English (UK) and English (AU) are available independently. New Zealand,
Ireland, South Africa, India, Singapore, Hong Kong, Malaysia and Malta use
British English by default; Canada uses American English. Existing explicit
language choices are retained. Users following their system language may
automatically switch to British or Australian English after updating.
The Japanese translation covers every message, with the official Second Life
Japanese terms; it draws with Japanese interface fonts (Meiryo UI, Yu Gothic
UI or MS UI Gothic) and writes dates the Japanese way. The other languages
use the Second Life terms of the Legacy Viewer's interface in that language,
and Chinese draws with the system's Chinese fonts (Microsoft YaHei or
Microsoft JhengHei on Windows). Fluent catalogues make it possible to add a
language; see [the translation guide](docs/TRANSLATING.md).

Find the language picker and the custom Fluent file option in
**Preferences › Language and updates**. Untranslated messages appear in
English. The "Language visible to scripts" setting is on by default, like
the Legacy Viewer. The translations are in `crates/aurora-i18n/locales/`.

### Frame limiter

The frame limiter is enabled at **60 fps by default** and can be disabled
or adjusted in Preferences › Graphics › Smoothness. Saved preferences are
preserved.

### HUDs

HUDs can be moved directly with Ctrl + drag (the key is configurable), without
opening the build tools. Hold the same key and scroll over a HUD to resize it
locally (Shift gives finer steps), including no-modify HUDs. Sizes from 10%
to 800% are saved per account by inventory name and creator, then restored on
new copies. Right-click a HUD to reset its size to 100% or forget its saved
size (the current copy keeps its size). While editing a HUD, scrolling
without the HUD key zooms the entire HUD view, revealing off-screen HUDs
while keeping their saved local sizes.

### RLVa

RLVa is off by default. Turn it on in **Preferences › RLVa › Enable
RLVa**: scripted outfits, furniture and experiences can then restrict and
drive your viewer with the RLV 3.4.3 / RLVa 2.4.2 commands. Turning it off
releases every restriction of the session and drops the queued commands;
attachment and folder locks never outlive the session. What is implemented,
command family by command family, is in [docs/RLVA.md](docs/RLVA.md).

### Animation Overrider (AO)

The **AO** button of the bottom bar opens a compact panel: the set, the
previous / next animation buttons of the state being played with the auto
cycle button between them, the AO switch, and swimming or water walking. The
run and flight boosts are in Settings › Movement. Its **Settings** button
opens the full Animation Overrider, with its movement editor and the
animation lists by category (General, Ground, Jumping, Flying, Swimming).
Each account remembers its last animation in every list and independent track
after reconnecting; automatic cycling continues according to the set's options.
Swimming has its own lists at the surface and underwater. Sets are kept under `#Aurora/Aurora AO`; at first
start, the sets of a Legacy Viewer `#Firestorm/#AO` folder are brought over.
Import a ZHAO notecard from the same folder as its animations. The AO is off at first, as in the Legacy Viewer. `cao on` /
`cao off` turn it on or off; `cao sit` toggles the sit, `cao sit off` replaces
the sit and `cao sit on` keeps the standard sit, like the Legacy Viewer. The demo
scenario is described in
[the test options](docs/TESTING.md#avatars-and-animations).

### Water effects

**Preferences › Aurora › Water** turns on the experimental enhanced water
(off by default): waves, foam, wet shores, caustics, reflections, wakes,
spray and an underwater view, each with its own switch, at the quality you
choose. They are local visual effects: objects and avatars keep the
simulator's physics.

### Shape editor

Open **Appearance › Edit worn shape**, use **Appearance › Edit Shape** in your
avatar's right-click menu, or right-click your worn shape in the
inventory and choose **Edit**. Nine body/face categories and a filter expose the
shape parameters as 0–100 sliders and numeric values, with male/female selection
and height in metres or feet. The images show the minimum and maximum effect on
your body under neutral lighting; clicking one changes the value by one percent. Preview visibility
and height units are remembered. Scroll the wheel over the categories to move
between them. Hints use the worn head, including rigged and static mesh heads,
and retain their images while new assets are prepared.

Changes are previewed locally until **Save**. **Save As** preserves the original
and wears the confirmed copy; Copy permission is required. **Cancel** restores
the current server appearance. Closing a modified shape offers Save, Discard or
Cancel. A shape without Modify is read-only and can only be copied unchanged;
a modifiable no-copy shape can be saved in place.

### Export your appearance XML

Open **Appearance**, click the gear menu and choose **Export my appearance XML…**.
Choose where to save `appearance.xml`. The option becomes available when your
own appearance has loaded. The file uses the Legacy Viewer’s appearance XML
format, including the shape parameters its wearable editor can import. It
holds the settings of everything you wear, items you may not modify included,
as in the Second Life viewer. It contains no texture or mesh files and does
not change what you are wearing.

### Hover height

Open **Appearance › Hover Height** to adjust your height from -3 to +3 m.
Automatic adjustment is off by default. Enable it to estimate ground contact
from your foot attachments and apply your saved offset. A manual height
change disables automatic adjustment; the automatic offset controls keep
it enabled. **Affect camera view** decides whether the camera follows the
height change. Your hover height is remembered per avatar.

### Photos

Open the photo mode from the toolbar or with **Ctrl+Shift+S**. It opens in
the **viewfinder**: the world full screen under a camera's overlay, its
display switched between Full, Essential and Hidden with **I**. Click the
subject to focus: the lens hunts, the AF point turns green on the avatar's
face and beeps twice. **Enter** is a two-stage shutter (held: the focus,
released: the photo), the wheel zooms the camera as usual, Alt + wheel
drives the underlined value of the bottom bar (the focal length at first,
the distance for manual focus with focus peaking), Alt + Shift + wheel the
aperture and Alt + Ctrl + wheel the exposure; Alt + click and the camera's
drags work as everywhere. **N** switches AF-S, AF-C and MF, **V** the
avatar or point area, **Tab** opens the quick menu, **H** the help, and
the dock on the right holds the same for the mouse, with every setting of
the photo panel in a drawer of three tabs. Without the keyboard: the value chosen in the
bottom bar becomes a lens ring to drag (or − and +), the focus mode and
area are choices at the start of the bar, and the dock's joystick button
shows a camera pad (turn, slide, a spring-loaded zoom rocker, the tilt, and
orbit, free or first person). **L** or the AE-L button holds the automatic
exposure, and the quick menu has a 2 s or 10 s self-timer. The photo panel anchored on the right and the
Legacy Viewer's floater remain in Preferences › Aurora › Photo window.

In the panel, choose a
destination (disk, inventory or profile feed), an aspect ratio and a
resolution. Disk photos support PNG, JPEG and BMP, with presets up to 8K (4K by default).
Inventory uploads use the grid's upload charge; the profile destination
offers a caption and an optional location.

**Photo quality** temporarily raises graphics settings and uses 8× MSAA
for the capture. The window also offers depth of field (aperture, largest
blur, quality, focus), exposure, time of day, cloud pause and worn-light
controls. Closing it restores your ordinary
graphics and lighting settings.

**Filters and effects**: the dock's three-circle button (or the **Filters**
section of the photo window) opens the effects panel. Its tabs hold the
Legacy Viewer's 30 photo filters, Aurora's 36 effects in five sections
(film, colour, lens, creative, depth) and **My LUTs**, where **Import a
.cube file…** adds a 3D LUT from Lightroom, DaVinci Resolve or Photoshop;
the search looks in all three. Point at an effect to try it live, click to
use it. **Replace the chosen one** swaps the selected effect, **Add on top**
stacks a new one (up to six): each line of **Active looks** can be switched
off, moved up or down, or taken out. The selected effect's **Strength** and
its own sliders (a glitch's amplitude and bands, a grain's size, a haze's
distance and colour…) are under the list, with **Default values**; your
settings are kept for each effect. **Before / after** puts a line on the
frame that you drag. The depth effects (Haze, Miniature 3D, Background blur,
Subject spotlight) focus where the depth of field focuses, or on the middle
of the photo. The photo is drawn with the same effects, at its resolution.

<p>
  <a href="https://auroraviewer.com/features/"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/readme/link-features-dark.svg"><img src="docs/readme/link-features-light.svg" alt="All the features: everything Aurora does" width="274"></picture></a>
  <a href="https://auroraviewer.com/news/"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/readme/link-news-dark.svg"><img src="docs/readme/link-news-light.svg" alt="What's new: latest release and news" width="274"></picture></a>
  <a href="https://github.com/Aurora-Viewer/Aurora-Viewer/wiki/Build-from-source"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/readme/link-build-dark.svg"><img src="docs/readme/link-build-light.svg" alt="Build it yourself: Rust, on any system" width="274"></picture></a><br>
  <a href="https://github.com/Aurora-Viewer/Aurora-Viewer/issues/new/choose"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/readme/link-bug-dark.svg"><img src="docs/readme/link-bug-light.svg" alt="Report a bug: tell us what went wrong" width="274"></picture></a>
  <a href="https://feedback.aurora-viewer.org"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/readme/link-idea-dark.svg"><img src="docs/readme/link-idea-light.svg" alt="Suggest an idea, and vote for others" width="274"></picture></a>
  <a href="https://github.com/Aurora-Viewer/Aurora-Viewer/wiki/Contributing"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/readme/link-contribute-dark.svg"><img src="docs/readme/link-contribute-light.svg" alt="Contribute: code, translate, test" width="274"></picture></a>
</p>

<br>

**Free software, under the [GPLv3](LICENSE).** A new codebase, not a fork: the parts ported from the Second Life viewer, Firestorm and Alchemy are credited file by file in [NOTICE.md](NOTICE.md).

[Attributions](https://auroraviewer.com/attributions/) · [Privacy](https://auroraviewer.com/privacy/) · [Security](SECURITY.md) · [Code signing policy](https://auroraviewer.com/code-signing/) · [AI use policy](https://auroraviewer.com/ai-policy/) · [Name and logo](TRADEMARKS.md)

<sub>Early development (0.x). This software is not provided or supported by Linden Lab, the makers of Second Life.<br>Second Life® is a trademark of Linden Research, Inc. © 2026 the Aurora Viewer contributors.</sub>

</div>
