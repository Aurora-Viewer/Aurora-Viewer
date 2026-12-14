// Read before every file of the engine (build.rs). The standard output of the
// engine's process carries the pictures and the sound (src/wire.rs): what the
// engine prints while it starts goes to the standard error instead.
#ifndef AURORA_PRELUDE_H
#define AURORA_PRELUDE_H

#include <stdio.h>

int aurora_doom_printf(const char *format, ...);
int aurora_doom_puts(const char *text);
int aurora_doom_putchar(int c);

#undef putchar
#define printf aurora_doom_printf
#define puts aurora_doom_puts
#define putchar aurora_doom_putchar

// The engine replaces a saved game without checking that the new one was
// written, and ends when it cannot be: its tics ask platform.c first. (In
// g_game.c the definition has "void" between its brackets, the call nothing.)
void aurora_doom_save(void);
#define G_DoSaveGame(arguments) AURORA_SAVE_##arguments
#define AURORA_SAVE_void aurora_doom_engine_save(void)
#define AURORA_SAVE_ aurora_doom_save()

#endif
