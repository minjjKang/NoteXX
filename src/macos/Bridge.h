// One editor per window. All calls are synchronous on the AppKit main thread.
typedef struct Editor Editor;
Editor * _Nonnull nx_create(void);
void nx_destroy(Editor * _Nonnull editor);
char * _Nonnull nx_request(Editor * _Nonnull editor, const char * _Nonnull json,
                           const char * _Nonnull text);
void nx_release(char * _Nonnull reply);

// Navigation dimensions use AppKit points, with the origin at the top left.
#include <stdbool.h>
typedef struct {
    int books, notes, height;
    bool stacked;
} PaneSizes;
PaneSizes nx_navigation(const Editor * _Nonnull editor, int width, int height);
void nx_resize_navigation(Editor * _Nonnull editor, int width, int height,
                          bool first, int position);
void nx_stack_lists(Editor * _Nonnull editor, bool stacked);
