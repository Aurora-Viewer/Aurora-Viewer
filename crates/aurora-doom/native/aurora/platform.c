// The platform layer of the DOOM engine for Aurora Viewer: what the engine asks
// of a computer (a screen, keys, a clock, a sound card), handed to
// src/engine.rs. It takes the place of doomgeneric's doomgeneric.c, i_video.c,
// i_input.c, i_sound.c, i_joystick.c and i_endoom.c, whose interfaces it
// implements:
//   Copyright (C) 1993-1996 by id Software, Inc.
//   Copyright (C) 2005-2014 Simon Howard
//   GNU General Public License, version 2 or (at your option) any later version
// Distributed here under GPL-3.0-or-later. See NOTICE.md.

#include <stdarg.h>
#include <string.h>

#include "config.h"
#include "d_event.h"
#include "d_main.h"
#include "doomkeys.h"
#include "doomstat.h"
#include "doomgeneric.h"
#include "g_game.h"
#include "i_endoom.h"
#include "i_joystick.h"
#include "i_sound.h"
#include "i_system.h"
#include "i_video.h"
#include "m_argv.h"
#include "m_menu.h"
#include "m_misc.h"
#include "p_local.h"
#include "p_saveg.h"
#include "r_state.h"
#include "tables.h"
#include "v_video.h"
#include "w_wad.h"
#include "z_zone.h"

// src/engine.rs
extern void aurora_doom_frame(const byte *pixels, const byte *palette, const int *status);
extern int aurora_doom_next_event(int *event);
extern int aurora_doom_sound_known(int lump);
extern void aurora_doom_sound_load(int lump, const byte *data, int length);
extern void aurora_doom_sound_start(int lump, int channel, int volume, int separation);
extern void aurora_doom_sound_params(int channel, int volume, int separation);
extern void aurora_doom_sound_stop(int channel);
extern int aurora_doom_sound_playing(int channel);

void D_DoomMain(void);
extern int mouseSensitivity;
extern int showMessages;
extern int show_endoom;
extern boolean secretexit;
void G_DoWorldDone(void);
void M_ClearMenus(void);
void aurora_doom_engine_save(void);
void G_DoCompleted(void);
extern boolean sendsave;
extern boolean advancedemo;
extern int numflats;
extern int numtextures;

// What src/wire.rs takes for granted.
#define CHECK(name, condition) typedef char check_##name[(condition) ? 1 : -1]
CHECK(size, SCREENWIDTH == 320 && SCREENHEIGHT == 200);
CHECK(level, GS_LEVEL == 0);
CHECK(maps, commercial == 2);

// ---------------------------------------------------------------- messages

int aurora_doom_printf(const char *format, ...)
{
    va_list args;
    int written;

    va_start(args, format);
    written = vfprintf(stderr, format, args);
    va_end(args);
    return written;
}

int aurora_doom_puts(const char *text)
{
    return fprintf(stderr, "%s\n", text);
}

int aurora_doom_putchar(int c)
{
    return fputc(c, stderr);
}

// ------------------------------------------------------------------ start

// I_Quit returns in doomgeneric; here the process is the game. The first
// function registered is the last one run, once the game and its options are
// saved.
static void EndProcess(void)
{
    exit(0);
}

// What the user chooses in the game's own menus. doomgeneric leaves the
// engine's file of settings out (m_config.c): this one takes its place, with
// the names the engine gives them and only values its menus can set.
#define OPTIONS "options.cfg"

static const struct
{
    const char *name;
    int *value;
    int least;
    int most;
} options[] = {
    { "mouse_sensitivity", &mouseSensitivity, 0, 9 },
    { "sfx_volume", &sfxVolume, 0, 15 },
    { "music_volume", &musicVolume, 0, 15 },
    { "show_messages", &showMessages, 0, 1 },
    { "screenblocks", &screenblocks, 3, 11 },
    { "detaillevel", &detailLevel, 0, 1 },
    { "usegamma", &usegamma, 0, 4 },
};

static void LoadOptions(void)
{
    FILE *file = fopen(OPTIONS, "r");
    char line[80];

    if (file == NULL)
    {
        // (stopped between the two last steps of SaveOptions)
        file = fopen(OPTIONS ".new", "r");
    }
    if (file == NULL)
    {
        return;
    }
    while (fgets(line, sizeof(line), file) != NULL)
    {
        char name[32];
        int value;
        size_t i;

        if (sscanf(line, "%31s %d", name, &value) != 2)
        {
            continue;
        }
        for (i = 0; i < arrlen(options); ++i)
        {
            if (strcmp(name, options[i].name) == 0 && value >= options[i].least && value <= options[i].most)
            {
                *options[i].value = value;
            }
        }
    }
    fclose(file);
}

static void SaveOptions(void)
{
    FILE *file = fopen(OPTIONS ".new", "w");
    boolean whole = true;
    size_t i;

    if (file == NULL)
    {
        return;
    }
    for (i = 0; i < arrlen(options); ++i)
    {
        whole = fprintf(file, "%s %d\n", options[i].name, *options[i].value) > 0 && whole;
    }
    // (the old ones stay when the disk is full)
    if (fclose(file) == 0 && whole)
    {
        remove(OPTIONS);
        rename(OPTIONS ".new", OPTIONS);
    }
}

static void SaveProgress(void);

void aurora_doom_start(int argc, char **argv)
{
    myargc = argc;
    myargv = argv;
    LoadOptions();
    // its farewell screen has no place here, and a game file may have none
    show_endoom = 0;
    I_AtExit(EndProcess, false);
    D_DoomMain();
    I_AtExit(SaveProgress, false);
    I_AtExit(SaveOptions, false);
}

// A level was finished, and the next one has not begun.
static boolean level_finished = false;

void aurora_doom_new_game(int skill, int episode, int map)
{
    level_finished = false;
    // asked before its first tic, the engine would go to its title instead
    advancedemo = false;
    M_ClearMenus();
    G_DeferedInitNew((skill_t) skill, episode, map);
}

// The engine ends with an error when it cannot open the file of a saved game,
// and puts a saved game cut short by a full disk in the place of the last one:
// there must be room for this one first (the largest are near 300 KB).
static boolean RoomToSave(void)
{
    static const byte nothing[4096];
    FILE *file = fopen(P_TempSaveGameFile(), "wb");
    boolean room = true;
    int i;

    if (file == NULL)
    {
        return false;
    }
    for (i = 0; i < 256 && room; ++i)
    {
        room = fwrite(nothing, sizeof(nothing), 1, file) == 1;
    }
    room = fclose(file) == 0 && room;
    remove(P_TempSaveGameFile());
    return room;
}

static boolean Save(void)
{
    if (!RoomToSave())
    {
        fprintf(stderr, "The game cannot be saved: no room, or a folder that cannot be written\n");
        players[consoleplayer].message = "GAME NOT SAVED: THE DISK IS FULL OR LOCKED";
        gameaction = ga_nothing;
        return false;
    }
    aurora_doom_engine_save();
    return true;
}

// The saves of the game's own menu (F2, F6): aurora_prelude.h.
void aurora_doom_save(void)
{
    Save();
}

int aurora_doom_save_game(int slot, char *description)
{
    if (!usergame || gamestate != GS_LEVEL || players[consoleplayer].playerstate != PST_LIVE)
    {
        return 0;
    }
    // The level is about to end, or another to begin: the engine forgets it
    // once it has saved, and the switch that ends a level works only once.
    if (gameaction != ga_nothing)
    {
        return 0;
    }
    G_SaveGame(slot, description);
    // It waits for the next tic, which may never come (the game is paused, or
    // about to end): between two tics it can be written at once.
    sendsave = false;
    return Save();
}

// The game saves itself when a level begins after another and when it ends,
// in a place of its own: the one after the six of its menus (AUTOSAVE,
// src/lib.rs).
#define AUTOSAVE 6

static void SaveProgress(void)
{
    char name[24];

    // Ended on the score or the story after a level: the next one begins, so
    // that the one just finished is not to be played again. (None follows the
    // last map of DOOM II, nor the story that ends an episode.)
    if (usergame && gamestate == GS_LEVEL && gameaction == ga_completed
     && players[consoleplayer].playerstate == PST_LIVE)
    {
        // (the tic that would have done it did not come)
        G_DoCompleted();
        level_finished = true;
    }
    if (level_finished && (gameaction == ga_nothing || gameaction == ga_worlddone)
     && (gamestate == GS_INTERMISSION || (gamestate == GS_FINALE && gamemode == commercial))
     && !(gamemode == commercial && gamemap == 30))
    {
        if (secretexit)
        {
            players[consoleplayer].didsecret = true;
        }
        G_DoWorldDone();
    }
    if (gamemode == commercial)
    {
        M_snprintf(name, sizeof(name), "MAP%02d", gamemap);
    }
    else
    {
        M_snprintf(name, sizeof(name), "E%dM%d", gameepisode, gamemap);
    }
    aurora_doom_save_game(AUTOSAVE, name);
}

void aurora_doom_between_tics(void)
{
    if (gamestate == GS_INTERMISSION || gamestate == GS_FINALE)
    {
        level_finished = usergame;
    }
    else if (level_finished && gamestate == GS_LEVEL && leveltime > 0 && gameaction == ga_nothing)
    {
        level_finished = false;
        // (the engine's own menu may have loaded another game meanwhile)
        if (gamemap == wminfo.next + 1 && leveltime < TICRATE)
        {
            SaveProgress();
        }
    }
}

void aurora_doom_load_game(int slot)
{
    level_finished = false;
    advancedemo = false;
    M_ClearMenus();
    G_LoadGame(P_SaveGameFile(slot));
}

// ---------------------------------------------------------------- picture

byte *I_VideoBuffer = NULL;
boolean screensaver_mode = false;
boolean screenvisible = true;
float mouse_acceleration = 1.0;
int mouse_threshold = 10;
int usegamma = 0;
int vanilla_keyboard_mapping = 1;
static byte current_palette[256 * 3];

// 0: the engine leaves the mouse to this layer (v_video.c).
int usemouse = 0;
// Never a network game (dummy.c).
boolean net_client_connected = false;
boolean drone = false;

void I_InitGraphics(void)
{
    // A large level saved past the size of 1993 ended the game with an error.
    vanilla_savegame_limit = 0;
    I_VideoBuffer = (byte *) Z_Malloc(SCREENWIDTH * SCREENHEIGHT, PU_STATIC, NULL);
    memset(I_VideoBuffer, 0, SCREENWIDTH * SCREENHEIGHT);
    screenvisible = true;
}

void I_FinishUpdate(void)
{
    player_t *player = &players[consoleplayer];
    int status[8];

    status[0] = gamestate;
    status[1] = menuactive;
    status[2] = usergame && !demoplayback;
    status[3] = player->playerstate == PST_LIVE;
    status[4] = gameepisode;
    status[5] = gamemap;
    status[6] = gameskill;
    status[7] = gamemode;
    aurora_doom_frame(I_VideoBuffer, current_palette, status);
}

void I_SetPalette(byte *palette)
{
    int i;

    for (i = 0; i < 256 * 3; ++i)
    {
        current_palette[i] = gammatable[usegamma][palette[i]];
    }
}

int I_GetPaletteIndex(int r, int g, int b)
{
    int best = 0;
    int best_diff = INT_MAX;
    int i;

    for (i = 0; i < 256; ++i)
    {
        int dr = r - current_palette[i * 3];
        int dg = g - current_palette[i * 3 + 1];
        int db = b - current_palette[i * 3 + 2];
        int diff = dr * dr + dg * dg + db * db;

        if (diff < best_diff)
        {
            best = i;
            best_diff = diff;
        }
    }
    return best;
}

void I_ReadScreen(byte *scr)
{
    memcpy(scr, I_VideoBuffer, SCREENWIDTH * SCREENHEIGHT);
}

void I_ShutdownGraphics(void) {}
void I_StartFrame(void) {}
void I_UpdateNoBlit(void) {}
void I_BeginRead(void) {}
void I_EndRead(void) {}
void I_SetWindowTitle(char *title) { (void) title; }
void I_GraphicsCheckCommandLine(void) {}
void I_SetGrabMouseCallback(grabmouse_callback_t func) { (void) func; }
void I_EnableLoadingDisk(void) {}
void I_BindVideoVariables(void) {}
void I_DisplayFPSDots(boolean dots_on) { (void) dots_on; }
void I_CheckIsScreensaver(void) {}

// ------------------------------------------------------------------- keys

void I_StartTic(void)
{
    int from[4];

    while (aurora_doom_next_event(from))
    {
        event_t event;

        memset(&event, 0, sizeof(event));
        event.type = (evtype_t) from[0];
        event.data1 = from[1];
        event.data2 = from[2];
        event.data3 = from[3];
        D_PostEvent(&event);
    }
}

// No joystick (the viewer's own mapping sends keys) and no farewell screen.
void I_InitJoystick(void) {}
void I_ShutdownJoystick(void) {}
void I_UpdateJoystick(void) {}
void I_BindJoystickVariables(void) {}
void I_Endoom(byte *data) { (void) data; }

// ------------------------------------------------------------------ sound

int snd_sfxdevice = SNDDEVICE_SB;
int snd_musicdevice = SNDDEVICE_NONE;
int snd_samplerate = 48000;
int snd_cachesize = 0;
int snd_maxslicetime_ms = 28;
char *snd_musiccmd = "";

void I_InitSound(boolean use_sfx_prefix) { (void) use_sfx_prefix; }
void I_ShutdownSound(void) {}
void I_UpdateSound(void) {}

int I_GetSfxLumpNum(sfxinfo_t *sfx)
{
    char name[9];

    if (sfx->link != NULL)
    {
        sfx = sfx->link;
    }
    M_snprintf(name, sizeof(name), "ds%s", sfx->name);
    return W_CheckNumForName(name);
}

int I_StartSound(sfxinfo_t *sfx, int channel, int vol, int sep)
{
    int lump = sfx->lumpnum;

    if (lump < 0)
    {
        return -1;
    }
    if (!aurora_doom_sound_known(lump))
    {
        aurora_doom_sound_load(lump, W_CacheLumpNum(lump, PU_STATIC), W_LumpLength(lump));
        W_ReleaseLumpNum(lump);
    }
    aurora_doom_sound_start(lump, channel, vol, sep);
    return channel;
}

void I_UpdateSoundParams(int channel, int vol, int sep)
{
    aurora_doom_sound_params(channel, vol, sep);
}

void I_StopSound(int channel)
{
    aurora_doom_sound_stop(channel);
}

boolean I_SoundIsPlaying(int channel)
{
    return aurora_doom_sound_playing(channel) != 0;
}

void I_PrecacheSounds(sfxinfo_t *sounds, int num_sounds)
{
    (void) sounds;
    (void) num_sounds;
}

// The music needs a synthesizer for the game's scores: not there yet.
void I_InitMusic(void) {}
void I_ShutdownMusic(void) {}
void I_SetMusicVolume(int volume) { (void) volume; }
void I_PauseSong(void) {}
void I_ResumeSong(void) {}
void *I_RegisterSong(void *data, int len) { (void) data; (void) len; return NULL; }
void I_UnRegisterSong(void *handle) { (void) handle; }
void I_PlaySong(void *handle, boolean looping) { (void) handle; (void) looping; }
void I_StopSong(void) {}
boolean I_MusicIsPlaying(void) { return false; }
void I_BindSoundVariables(void) {}

// ---------------------------------------------------------------- tabletop

// What moves in the level, as numbers, for the viewer's model of it
// (src/moving.rs names each of these numbers; src/level.rs reads the level
// itself from the game file). Nothing is written past `max`; the length is returned.

typedef struct
{
    int *out;
    int max;
    int length;
} numbers_t;

static void Put(numbers_t *to, int number)
{
    if (to->length < to->max)
    {
        to->out[to->length] = number;
    }
    ++to->length;
}

static int SpriteName(spritenum_t sprite)
{
    const char *name = sprnames[sprite];
    int packed = 0;
    int i;

    for (i = 0; i < 4 && name[i] != '\0'; ++i)
    {
        packed |= (int) ((unsigned int) (byte) name[i] << (8 * i));
    }
    return packed;
}

static boolean IsDrawn(const thinker_t *thinker)
{
    return thinker->function.acp1 == (actionf_p1) P_MobjThinker
        && (((const mobj_t *) thinker)->flags & MF_NOSECTOR) == 0;
}

int aurora_doom_table(int *out, int max)
{
    numbers_t to = { out, max, 0 };
    const player_t *player = &players[consoleplayer];
    const boolean level = gamestate == GS_LEVEL && player->mo != NULL;
    const thinker_t *thinker;
    int moved_textures = 0;
    int moved_flats = 0;
    int things = 0;
    int i;

    Put(&to, level);
    if (!level)
    {
        return to.length;
    }
    for (i = 0; i < numtextures; ++i)
    {
        moved_textures += texturetranslation[i] != i;
    }
    for (i = 0; i < numflats; ++i)
    {
        moved_flats += flattranslation[i] != i;
    }
    for (thinker = thinkercap.next; thinker != &thinkercap; thinker = thinker->next)
    {
        things += IsDrawn(thinker);
    }
    Put(&to, gameepisode);
    Put(&to, gamemap);
    Put(&to, skyflatnum);
    Put(&to, player->mo->x);
    Put(&to, player->mo->y);
    Put(&to, player->mo->z);
    Put(&to, (int) player->mo->angle);
    Put(&to, player->extralight);
    Put(&to, numsectors);
    Put(&to, numsides);
    Put(&to, moved_textures);
    Put(&to, moved_flats);
    Put(&to, things);
    for (i = 0; i < numsectors; ++i)
    {
        Put(&to, sectors[i].floorheight);
        Put(&to, sectors[i].ceilingheight);
        Put(&to, sectors[i].floorpic);
        Put(&to, sectors[i].ceilingpic);
        Put(&to, sectors[i].lightlevel);
    }
    for (i = 0; i < numsides; ++i)
    {
        Put(&to, sides[i].textureoffset);
        Put(&to, sides[i].rowoffset);
        Put(&to, sides[i].toptexture);
        Put(&to, sides[i].midtexture);
        Put(&to, sides[i].bottomtexture);
    }
    for (i = 0; i < numtextures; ++i)
    {
        if (texturetranslation[i] != i)
        {
            Put(&to, i);
            Put(&to, texturetranslation[i]);
        }
    }
    for (i = 0; i < numflats; ++i)
    {
        if (flattranslation[i] != i)
        {
            Put(&to, i);
            Put(&to, flattranslation[i]);
        }
    }
    for (thinker = thinkercap.next; thinker != &thinkercap; thinker = thinker->next)
    {
        const mobj_t *thing = (const mobj_t *) thinker;

        if (!IsDrawn(thinker))
        {
            continue;
        }
        // the place in memory tells a thing from another while it lives
        Put(&to, (int) (((size_t) thing >> 4) ^ ((size_t) thing->type << 24)));
        Put(&to, thing->x);
        Put(&to, thing->y);
        Put(&to, thing->z);
        Put(&to, (int) thing->angle);
        Put(&to, SpriteName(thing->sprite));
        Put(&to, thing->frame & FF_FRAMEMASK);
        Put(&to, ((thing->flags & MF_SHADOW) != 0)
            | ((thing->frame & FF_FULLBRIGHT) != 0) << 1
            | (thing->player == player) << 2
            | (thing->z <= thing->floorz) << 3
            | (int) (thing->subsector->sector - sectors) << 8);
    }
    return to.length;
}
