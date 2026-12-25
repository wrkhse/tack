// Takes the socket that launchd or systemd opened for us and holds while we are not running.
#include <fcntl.h>
#include <stdint.h>
#include <stdlib.h>
#include <unistd.h>
#ifdef __APPLE__
#include <launch.h>
#include <sys/socket.h>
#endif

// The listening socket, or -1 when a person started us.
int32_t tack_handed(void) {
    int fd = -1;
#ifdef __APPLE__
    int *fds = NULL;
    size_t count = 0;
    if (launch_activate_socket("tack", &fds, &count) == 0 && count == 1) fd = fds[0];
    free(fds);
    // Connections inherit this. Without it Blood sets it on each, which fails once the client has hung up.
    int on = 1;
    if (fd >= 0) setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &on, sizeof on);
#else
    const char *pid = getenv("LISTEN_PID"), *count = getenv("LISTEN_FDS");
    if (pid && count && atol(pid) == getpid() && atol(count) == 1) fd = 3;
#endif
    if (fd >= 0) fcntl(fd, F_SETFD, FD_CLOEXEC);
    return fd;
}
