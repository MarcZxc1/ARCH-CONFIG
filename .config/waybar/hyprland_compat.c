#define _GNU_SOURCE
#include <dlfcn.h>
#include <sys/socket.h>
#include <sys/un.h>
#include <string.h>
#include <unistd.h>
#include <stdio.h>
#include <stdlib.h>
#include <ctype.h>

static int (*real_connect)(int sockfd, const struct sockaddr *addr, socklen_t addrlen) = NULL;
static ssize_t (*real_write)(int fd, const void *buf, size_t count) = NULL;
static ssize_t (*real_send)(int fd, const void *buf, size_t len, int flags) = NULL;
static int (*real_close)(int fd) = NULL;

static int is_hypr_socket[4096] = {0};

int connect(int sockfd, const struct sockaddr *addr, socklen_t addrlen) {
    if (!real_connect) real_connect = dlsym(RTLD_NEXT, "connect");
    int res = real_connect(sockfd, addr, addrlen);
    if (res == 0 && addr && addr->sa_family == AF_UNIX && sockfd >= 0 && sockfd < 4096) {
        const struct sockaddr_un *un = (const struct sockaddr_un *)addr;
        if (strstr(un->sun_path, "/.socket.sock")) {
            is_hypr_socket[sockfd] = 1;
        }
    }
    return res;
}

int close(int fd) {
    if (!real_close) real_close = dlsym(RTLD_NEXT, "close");
    if (fd >= 0 && fd < 4096) {
        is_hypr_socket[fd] = 0;
    }
    return real_close(fd);
}

static int transform_request(const char *req, size_t len, char *out, size_t out_max) {
    if (strncmp(req, "dispatch workspace ", 19) == 0) {
        const char *arg = req + 19;
        while (*arg == ' ') arg++;
        char val[256];
        size_t l = strlen(arg);
        if (l >= sizeof(val)) l = sizeof(val) - 1;
        strncpy(val, arg, l);
        val[l] = '\0';
        char *end = val + strlen(val) - 1;
        while (end >= val && (*end == '\n' || *end == '\r' || *end == ' ')) {
            *end = '\0';
            end--;
        }
        char *v = val;
        if (strncmp(v, "name:", 5) == 0) {
            v += 5;
            snprintf(out, out_max, "/dispatch hl.dsp.focus({ workspace = \"%s\" })", v);
        } else {
            int is_num = 1;
            for (char *p = v; *p; p++) {
                if (!isdigit(*p)) { is_num = 0; break; }
            }
            if (is_num && *v) {
                snprintf(out, out_max, "/dispatch hl.dsp.focus({ workspace = %s })", v);
            } else {
                snprintf(out, out_max, "/dispatch hl.dsp.focus({ workspace = \"%s\" })", v);
            }
        }
        return 1;
    } else if (strncmp(req, "dispatch focusworkspaceoncurrentmonitor ", 40) == 0) {
        const char *arg = req + 40;
        while (*arg == ' ') arg++;
        char val[256];
        size_t l = strlen(arg);
        if (l >= sizeof(val)) l = sizeof(val) - 1;
        strncpy(val, arg, l);
        val[l] = '\0';
        char *end = val + strlen(val) - 1;
        while (end >= val && (*end == '\n' || *end == '\r' || *end == ' ')) {
            *end = '\0';
            end--;
        }
        char *v = val;
        if (strncmp(v, "name:", 5) == 0) {
            v += 5;
            snprintf(out, out_max, "/dispatch hl.dsp.focus({ workspace = \"%s\", on_current_monitor = true })", v);
        } else {
            int is_num = 1;
            for (char *p = v; *p; p++) {
                if (!isdigit(*p)) { is_num = 0; break; }
            }
            if (is_num && *v) {
                snprintf(out, out_max, "/dispatch hl.dsp.focus({ workspace = %s, on_current_monitor = true })", v);
            } else {
                snprintf(out, out_max, "/dispatch hl.dsp.focus({ workspace = \"%s\", on_current_monitor = true })", v);
            }
        }
        return 1;
    } else if (strncmp(req, "dispatch togglespecialworkspace", 31) == 0) {
        const char *arg = req + 31;
        while (*arg == ' ') arg++;
        char val[256];
        size_t l = strlen(arg);
        if (l >= sizeof(val)) l = sizeof(val) - 1;
        strncpy(val, arg, l);
        val[l] = '\0';
        char *end = val + strlen(val) - 1;
        while (end >= val && (*end == '\n' || *end == '\r' || *end == ' ')) {
            *end = '\0';
            end--;
        }
        if (*val) {
            snprintf(out, out_max, "/dispatch hl.dsp.workspace.toggle_special(\"%s\")", val);
        } else {
            snprintf(out, out_max, "/dispatch hl.dsp.workspace.toggle_special(\"\")");
        }
        return 1;
    }
    return 0;
}

ssize_t write(int fd, const void *buf, size_t count) {
    if (!real_write) real_write = dlsym(RTLD_NEXT, "write");
    if (fd >= 0 && fd < 4096 && is_hypr_socket[fd] && count > 0) {
        char req[1024];
        size_t len = count < sizeof(req) - 1 ? count : sizeof(req) - 1;
        memcpy(req, buf, len);
        req[len] = '\0';

        char new_req[1024];
        if (transform_request(req, len, new_req, sizeof(new_req))) {
            return real_write(fd, new_req, strlen(new_req));
        }
    }
    return real_write(fd, buf, count);
}

ssize_t send(int fd, const void *buf, size_t len, int flags) {
    if (!real_send) real_send = dlsym(RTLD_NEXT, "send");
    if (fd >= 0 && fd < 4096 && is_hypr_socket[fd] && len > 0) {
        char req[1024];
        size_t l = len < sizeof(req) - 1 ? len : sizeof(req) - 1;
        memcpy(req, buf, l);
        req[l] = '\0';

        char new_req[1024];
        if (transform_request(req, l, new_req, sizeof(new_req))) {
            return real_send(fd, new_req, strlen(new_req), flags);
        }
    }
    return real_send(fd, buf, len, flags);
}
