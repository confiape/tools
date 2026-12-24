/* Starts the process that works with the files of the user. The argument is
 * the library of the app, which has all the code. */
#include <dlfcn.h>
#include <stdio.h>

int main(int count, char **arguments) {
    void *library = count > 1 ? dlopen(arguments[1], RTLD_NOW) : NULL;
    void (*work)(void) = library ? (void (*)(void))dlsym(library, "tools_worker_main") : NULL;
    if (!work) {
        fprintf(stderr, "launcher: %s\n", count > 1 ? dlerror() : "no library");
        return 127;
    }
    work();
    return 0;
}
