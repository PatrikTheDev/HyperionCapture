// capgrab: prototype client for MediaTek's vendor.mediatek.hardware.capture.ICapture
// HAL on the TCL 55C7L (MT5896). Runs from `adb shell` (SELinux domain: shell).
//
// The wire format was reverse-engineered from
// /vendor/lib/vendor.mediatek.hardware.capture-V1-ndk.so (see docs/mediatek-tv/findings.md).
// The public NDK has no C++ binder helpers, so parcels are marshalled by hand with
// the C API. Platform-only symbols are resolved with dlsym from libbinder_ndk.so.
//
// Usage (all args are key=value):
//   capgrab once  w=160 h=90 out=/data/local/tmp/frame.raw [field overrides]
//   capgrab bench w=160 h=90 n=200 [reinfo=1] [field overrides]
//   capgrab fields            # list CaptureInfo scalar fields and defaults
// Field overrides: f.<name>=<value>, e.g. f.capPoint=9 f.outFormat=2

#include <android/binder_ibinder.h>
#include <android/binder_parcel.h>
#include <android/binder_status.h>
#include <dlfcn.h>
#include <fcntl.h>
#include <linux/dma-heap.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <time.h>
#include <unistd.h>

#include <algorithm>
#include <cerrno>
#include <cinttypes>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <functional>
#include <map>
#include <string>
#include <vector>

static const char* kService = "vendor.mediatek.hardware.capture.ICapture/default";
static const char* kDescriptor = "vendor.mediatek.hardware.capture.ICapture";
[[maybe_unused]] static const char* kCbDescriptor ="vendor.mediatek.hardware.capture.ICaptureCallback";

// ICapture transaction codes (declaration order, from the BpCapture proxies).
enum : transaction_code_t {
    TX_captureOnce = FIRST_CALL_TRANSACTION + 0,
    TX_captureOnceWithCallback,
    TX_close,
    TX_frameProcessDone,
    TX_getCaptureCapabilityInfo,
    TX_initLib,
    TX_open,
    TX_setCallback,
    TX_setCaptureFrameInfo,
    TX_setCaptureInfo,
    TX_startCapture,
    TX_stopCapture,
    TX_startAllSourceRotation,
    TX_stopAllSourceRotation,
    TX_getOsdCaptureInfo,
    TX_notifyContinueCapture,
    TX_setVideoZoomEnable,
};

// ---------------------------------------------------------------- platform symbols
using FnGetService = AIBinder* (*)(const char*);
using FnMarkVintf = void (*)(AIBinder*);
using FnStartPool = void (*)();
static FnGetService pWaitForService, pCheckService;
static FnMarkVintf pMarkVintf;
static FnStartPool pStartThreadPool;

static void loadPlatform() {
    void* h = dlopen("libbinder_ndk.so", RTLD_NOW);
    if (!h) { fprintf(stderr, "dlopen libbinder_ndk: %s\n", dlerror()); exit(1); }
    pWaitForService = (FnGetService)dlsym(h, "AServiceManager_waitForService");
    pCheckService = (FnGetService)dlsym(h, "AServiceManager_checkService");
    pMarkVintf = (FnMarkVintf)dlsym(h, "AIBinder_markVintfStability");
    pStartThreadPool = (FnStartPool)dlsym(h, "ABinderProcess_startThreadPool");
    if (!pCheckService) { fprintf(stderr, "AServiceManager_checkService missing\n"); exit(1); }
}

static double nowMs() {
    timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return ts.tv_sec * 1e3 + ts.tv_nsec / 1e6;
}

// ---------------------------------------------------------------- parcel helpers
#define CHK(x) do { binder_status_t _s = (x); if (_s != STATUS_OK) return _s; } while (0)

// AIDL structured parcelable framing: int32 total size, fields, size back-patched.
struct ParcelableScope {
    AParcel* p;
    int32_t start;
    explicit ParcelableScope(AParcel* p) : p(p), start(AParcel_getDataPosition(p)) { AParcel_writeInt32(p, 0); }
    binder_status_t finish() {
        int32_t end = AParcel_getDataPosition(p);
        CHK(AParcel_setDataPosition(p, start));
        CHK(AParcel_writeInt32(p, end - start));
        return AParcel_setDataPosition(p, end);
    }
};

struct WinInfo { int32_t x = 0, y = 0, w = 0, h = 0; };

static binder_status_t writeWin(AParcel* p, const WinInfo& w) {
    CHK(AParcel_writeInt32(p, 1));  // non-null marker for nested parcelable
    ParcelableScope s(p);
    CHK(AParcel_writeInt32(p, w.x));
    CHK(AParcel_writeInt32(p, w.y));
    CHK(AParcel_writeInt32(p, w.w));
    CHK(AParcel_writeInt32(p, w.h));
    return s.finish();
}

// android.hardware.common.NativeHandle { ParcelFileDescriptor[] fds; int[] ints; }
static binder_status_t writeNativeHandle(AParcel* p, const std::vector<int>& fds) {
    CHK(AParcel_writeInt32(p, 1));
    ParcelableScope s(p);
    CHK(AParcel_writeInt32(p, (int32_t)fds.size()));
    for (int fd : fds) CHK(AParcel_writeParcelFileDescriptor(p, fd));
    CHK(AParcel_writeInt32Array(p, nullptr, 0));  // ints: empty
    return s.finish();
}

// BufInfo { byte; int; byte; int; long; byte; } -- left zeroed, like TCL's client.
static binder_status_t writeBufInfo(AParcel* p) {
    CHK(AParcel_writeInt32(p, 1));
    ParcelableScope s(p);
    CHK(AParcel_writeByte(p, 0));
    CHK(AParcel_writeInt32(p, 0));
    CHK(AParcel_writeByte(p, 0));
    CHK(AParcel_writeInt32(p, 0));
    CHK(AParcel_writeInt64(p, 0));
    CHK(AParcel_writeByte(p, 0));
    return s.finish();
}

// GopDispInfo { bool; byte; int; int; byte; }
static binder_status_t writeGopDispInfo(AParcel* p) {
    CHK(AParcel_writeInt32(p, 1));
    ParcelableScope s(p);
    CHK(AParcel_writeBool(p, false));
    CHK(AParcel_writeByte(p, 0));
    CHK(AParcel_writeInt32(p, 0));
    CHK(AParcel_writeInt32(p, 0));
    CHK(AParcel_writeByte(p, 0));
    return s.finish();
}

// ---------------------------------------------------------------- CaptureInfo
// Field order = wire order. Names are inferred (see findings doc); unknowns are named
// after their C++ member offset. Types: 'i' int32, 'l' int64, 'b' byte, 'z' bool.
struct Field { const char* name; char type; int64_t def; };
static std::vector<Field> kCaptureInfoScalarsA = {
    {"capPoint", 'i', 10}, {"l08", 'l', 0},        {"srcWidth", 'i', 3840}, {"srcHeight", 'i', 2160},
    {"srcFormat", 'b', 0}, {"hwEngine", 'b', 0},   {"i1c", 'i', 0},         {"isSecure", 'z', 0},
    {"fps", 'i', 60},      {"b28", 'b', 0},        {"b29", 'b', 0},         {"b2a", 'b', 0},
    {"i2c", 'i', 0},
};
// crop (CaptureWinInfo) goes here: crop.x/crop.y/crop.w/crop.h
static std::vector<Field> kCaptureInfoScalarsB = {
    {"outWidth", 'i', 160}, {"outHeight", 'i', 90}, {"i48", 'i', 0}, {"i4c", 'i', 0},
    {"i50", 'i', 0},        {"outFormat", 'i', 1},  {"i58", 'i', 0}, {"i5c", 'i', 0},
};
// buffer (NativeHandle), BufInfo go here
static std::vector<Field> kCaptureInfoScalarsC = {
    {"b98", 'z', 0}, {"b99", 'b', 0}, {"b9a", 'b', 0}, {"b9b", 'z', 0},
};
// GopDispInfo goes here
static std::vector<Field> kCaptureInfoScalarsD = {
    {"bac", 'z', 0}, {"bad", 'z', 0}, {"bae", 'z', 0}, {"ib0", 'i', 0}, {"bb4", 'z', 1},
};

using Values = std::map<std::string, int64_t>;

static binder_status_t writeScalars(AParcel* p, const std::vector<Field>& fs, const Values& v) {
    for (const auto& f : fs) {
        int64_t x = v.at(f.name);
        switch (f.type) {
            case 'i': CHK(AParcel_writeInt32(p, (int32_t)x)); break;
            case 'l': CHK(AParcel_writeInt64(p, x)); break;
            case 'b': CHK(AParcel_writeByte(p, (int8_t)x)); break;
            case 'z': CHK(AParcel_writeBool(p, x != 0)); break;
        }
    }
    return STATUS_OK;
}

static binder_status_t writeCaptureInfo(AParcel* p, const Values& v, int bufFd) {
    CHK(AParcel_writeInt32(p, 1));  // non-null `in` parcelable
    ParcelableScope s(p);
    CHK(writeScalars(p, kCaptureInfoScalarsA, v));
    WinInfo crop{(int32_t)v.at("crop.x"), (int32_t)v.at("crop.y"), (int32_t)v.at("crop.w"), (int32_t)v.at("crop.h")};
    CHK(writeWin(p, crop));
    CHK(writeScalars(p, kCaptureInfoScalarsB, v));
    CHK(writeNativeHandle(p, bufFd >= 0 ? std::vector<int>{bufFd} : std::vector<int>{}));
    CHK(writeBufInfo(p));
    CHK(writeScalars(p, kCaptureInfoScalarsC, v));
    CHK(writeGopDispInfo(p));
    CHK(writeScalars(p, kCaptureInfoScalarsD, v));
    return s.finish();
}

static Values defaultValues() {
    Values v;
    for (auto* fs : {&kCaptureInfoScalarsA, &kCaptureInfoScalarsB, &kCaptureInfoScalarsC, &kCaptureInfoScalarsD})
        for (const auto& f : *fs) v[f.name] = f.def;
    v["crop.x"] = 0; v["crop.y"] = 0; v["crop.w"] = 3840; v["crop.h"] = 2160;
    return v;
}

// ---------------------------------------------------------------- binder plumbing
static void* noCreate(void* args) { return args; }
static void noDestroy(void*) {}
static binder_status_t noTransact(AIBinder*, transaction_code_t, const AParcel*, AParcel*) {
    return STATUS_UNKNOWN_TRANSACTION;
}

static AIBinder* gCapture;
static bool gVerbose = true;

// Runs one ICapture transaction. `rd` may be null. Returns false on any failure.
static bool call(const char* name, transaction_code_t code,
                 const std::function<binder_status_t(AParcel*)>& wr,
                 const std::function<binder_status_t(const AParcel*)>& rd) {
    AParcel* in = nullptr;
    AParcel* out = nullptr;
    binder_status_t st = AIBinder_prepareTransaction(gCapture, &in);
    if (st != STATUS_OK) { fprintf(stderr, "%s: prepareTransaction %d\n", name, st); return false; }
    if (wr && (st = wr(in)) != STATUS_OK) {
        fprintf(stderr, "%s: marshal %d\n", name, st);
        AParcel_delete(in);
        return false;
    }
    st = AIBinder_transact(gCapture, code, &in, &out, 0);  // consumes `in`
    if (st != STATUS_OK) { fprintf(stderr, "%s: transact %d\n", name, st); return false; }
    AStatus* status = nullptr;
    st = AParcel_readStatusHeader(out, &status);
    bool ok = st == STATUS_OK && AStatus_isOk(status);
    if (!ok) {
        const char* d = status ? AStatus_getDescription(status) : nullptr;
        fprintf(stderr, "%s: status %d %s\n", name, st, d ? d : "");
        if (d) AStatus_deleteDescription(d);
    } else if (rd && (st = rd(out)) != STATUS_OK) {
        fprintf(stderr, "%s: unmarshal %d\n", name, st);
        ok = false;
    }
    if (status) AStatus_delete(status);
    AParcel_delete(out);
    return ok;
}

static bool callRet(const char* name, transaction_code_t code,
                    const std::function<binder_status_t(AParcel*)>& wr, int32_t* ret) {
    return call(name, code, wr, [&](const AParcel* p) { return AParcel_readInt32(p, ret); });
}

static int32_t readParcelableInts(const AParcel* p, int32_t* outVals, int maxVals) {
    int32_t nonNull = 0, size = 0;
    if (AParcel_readInt32(p, &nonNull) != STATUS_OK || !nonNull) return -1;
    int32_t start = AParcel_getDataPosition(p);
    if (AParcel_readInt32(p, &size) != STATUS_OK) return -1;
    int n = 0;
    while (n < maxVals && AParcel_getDataPosition(p) - start < size) {
        if (AParcel_readInt32(p, &outVals[n]) != STATUS_OK) break;
        n++;
    }
    AParcel_setDataPosition(p, start + size);
    return n;
}

// ---------------------------------------------------------------- dma-heap buffer
struct DmaBuf { int fd = -1; size_t size = 0; uint8_t* map = nullptr; };

static bool allocDmaBuf(const char* heap, size_t size, DmaBuf* b) {
    std::string path = std::string("/dev/dma_heap/") + heap;
    int hfd = open(path.c_str(), O_RDONLY | O_CLOEXEC);
    if (hfd < 0) { fprintf(stderr, "open %s: %s\n", path.c_str(), strerror(errno)); return false; }
    dma_heap_allocation_data a{};
    a.len = size;
    a.fd_flags = O_RDWR | O_CLOEXEC;
    if (ioctl(hfd, DMA_HEAP_IOCTL_ALLOC, &a) < 0) {
        fprintf(stderr, "DMA_HEAP_IOCTL_ALLOC(%s, %zu): %s\n", heap, size, strerror(errno));
        close(hfd);
        return false;
    }
    close(hfd);
    b->fd = (int)a.fd;
    b->size = size;
    void* m = mmap(nullptr, size, PROT_READ | PROT_WRITE, MAP_SHARED, b->fd, 0);
    if (m == MAP_FAILED) { fprintf(stderr, "mmap dmabuf: %s\n", strerror(errno)); return false; }
    b->map = (uint8_t*)m;
    return true;
}

// ---------------------------------------------------------------- capture session
struct Session {
    int32_t id = -1;
    DmaBuf buf;
};

static bool openSession(Session* s) {
    int32_t vals[4] = {};
    int n = 0;
    bool ok = call("open", TX_open, nullptr, [&](const AParcel* p) {
        n = readParcelableInts(p, vals, 4);
        return n >= 0 ? STATUS_OK : STATUS_BAD_VALUE;
    });
    if (!ok) return false;
    printf("open -> captureId=0x%x ret=%d (n=%d)\n", vals[0], vals[1], n);
    if (vals[1] != 0) return false;
    s->id = vals[0];
    return true;
}

static bool setCaptureInfo(Session* s, const Values& v) {
    int32_t ret = -1;
    bool ok = callRet("setCaptureInfo", TX_setCaptureInfo, [&](AParcel* p) {
        CHK(AParcel_writeInt32(p, s->id));
        return writeCaptureInfo(p, v, s->buf.fd);
    }, &ret);
    if (gVerbose) printf("setCaptureInfo -> ok=%d ret=%d\n", ok, ret);
    return ok && ret == 0;
}

static bool captureOnce(Session* s, int32_t* retOut = nullptr) {
    int32_t ret = -1;
    bool ok = callRet("captureOnce", TX_captureOnce, [&](AParcel* p) { return AParcel_writeInt32(p, s->id); }, &ret);
    if (retOut) *retOut = ret;
    return ok && ret == 0;
}

static void closeSession(Session* s) {
    if (s->id != -1) {
        int32_t ret = -1;
        callRet("close", TX_close, [&](AParcel* p) { return AParcel_writeInt32(p, s->id); }, &ret);
        printf("close -> ret=%d\n", ret);
    }
    if (s->buf.map) munmap(s->buf.map, s->buf.size);
    if (s->buf.fd >= 0) close(s->buf.fd);
}

// ---------------------------------------------------------------- args
static std::map<std::string, std::string> parseArgs(int argc, char** argv, int from) {
    std::map<std::string, std::string> m;
    for (int i = from; i < argc; i++) {
        const char* eq = strchr(argv[i], '=');
        if (!eq) { fprintf(stderr, "bad arg %s (want key=value)\n", argv[i]); exit(2); }
        m[std::string(argv[i], eq - argv[i])] = eq + 1;
    }
    return m;
}

static int64_t argInt(const std::map<std::string, std::string>& a, const char* k, int64_t def) {
    auto it = a.find(k);
    return it == a.end() ? def : strtoll(it->second.c_str(), nullptr, 0);
}

static Values buildValues(const std::map<std::string, std::string>& a) {
    Values v = defaultValues();
    v["outWidth"] = argInt(a, "w", v["outWidth"]);
    v["outHeight"] = argInt(a, "h", v["outHeight"]);
    for (const auto& [k, val] : a) {
        if (k.rfind("f.", 0) != 0) continue;
        std::string name = k.substr(2);
        if (!v.count(name)) { fprintf(stderr, "unknown field %s (see `capgrab fields`)\n", name.c_str()); exit(2); }
        v[name] = strtoll(val.c_str(), nullptr, 0);
    }
    return v;
}

static size_t bufferSize(const Values& v, const std::map<std::string, std::string>& a) {
    // Generous: the DIP may align pitch/height. Overridable with size=.
    size_t w = (size_t)((v.at("outWidth") + 63) & ~63);
    size_t h = (size_t)((v.at("outHeight") + 15) & ~15);
    size_t def = ((w * h * 4) + 4095) & ~(size_t)4095;
    return (size_t)argInt(a, "size", (int64_t)def);
}

// ---------------------------------------------------------------- main
static int usage() {
    fprintf(stderr,
            "capgrab once  w=160 h=90 out=/data/local/tmp/frame.raw [heap=..] [f.<field>=v ...]\n"
            "capgrab bench w=160 h=90 n=200 [reinfo=1] [f.<field>=v ...]\n"
            "capgrab fields\n");
    return 2;
}

int main(int argc, char** argv) {
    if (argc < 2) return usage();
    std::string mode = argv[1];
    if (mode == "fields") {
        Values v = defaultValues();
        for (const auto& [k, val] : v) printf("%-10s %" PRId64 "\n", k.c_str(), val);
        return 0;
    }
    if (mode != "once" && mode != "bench") return usage();
    auto a = parseArgs(argc, argv, 2);
    Values v = buildValues(a);
    std::string heap = a.count("heap") ? a["heap"] : "mtk_dip_capture_uncached";

    loadPlatform();
    AIBinder* raw = pCheckService(kService);
    if (!raw) { fprintf(stderr, "service %s not found\n", kService); return 1; }
    AIBinder_Class* cls = AIBinder_Class_define(kDescriptor, noCreate, noDestroy, noTransact);
    if (!AIBinder_associateClass(raw, cls)) { fprintf(stderr, "associateClass failed (descriptor mismatch?)\n"); return 1; }
    gCapture = raw;

    Session s;
    if (!allocDmaBuf(heap.c_str(), bufferSize(v, a), &s.buf)) return 1;
    memset(s.buf.map, 0xAB, s.buf.size);  // sentinel: tells us whether the DIP wrote anything
    printf("buffer: heap=%s size=%zu fd=%d\n", heap.c_str(), s.buf.size, s.buf.fd);

    int rc = 1;
    if (!openSession(&s)) goto done;
    if (!setCaptureInfo(&s, v)) goto done;

    if (mode == "once") {
        int32_t ret = -1;
        double t0 = nowMs();
        bool ok = captureOnce(&s, &ret);
        double t1 = nowMs();
        printf("captureOnce -> ok=%d ret=%d (%.2f ms)\n", ok, ret, t1 - t0);
        size_t untouched = 0;
        for (size_t i = 0; i < s.buf.size; i++) untouched += s.buf.map[i] == 0xAB;
        printf("bytes still 0xAB: %zu / %zu\n", untouched, s.buf.size);
        std::string out = a.count("out") ? a["out"] : "/data/local/tmp/frame.raw";
        FILE* f = fopen(out.c_str(), "wb");
        if (!f) { fprintf(stderr, "fopen %s: %s\n", out.c_str(), strerror(errno)); goto done; }
        fwrite(s.buf.map, 1, s.buf.size, f);
        fclose(f);
        printf("wrote %s (%" PRId64 "x%" PRId64 " requested)\n", out.c_str(), v["outWidth"], v["outHeight"]);
        rc = ok ? 0 : 1;
    } else {
        int n = (int)argInt(a, "n", 200);
        bool reinfo = argInt(a, "reinfo", 0) != 0;
        gVerbose = false;
        std::vector<double> cap, rd;
        cap.reserve(n);
        rd.reserve(n);
        size_t frameBytes = (size_t)(v["outWidth"] * v["outHeight"] * 4);
        uint64_t checksum = 0, prevSum = 0;
        int fails = 0, changed = 0;
        double start = nowMs();
        for (int i = 0; i < n; i++) {
            double t0 = nowMs();
            if (reinfo && !setCaptureInfo(&s, v)) { fails++; continue; }
            int32_t ret = -1;
            if (!captureOnce(&s, &ret)) { fails++; if (fails < 5) fprintf(stderr, "captureOnce ret=%d\n", ret); continue; }
            double t1 = nowMs();
            // Simulate ambilight work: read every byte of the frame once.
            uint64_t sum = 0;
            const uint32_t* px = (const uint32_t*)s.buf.map;
            for (size_t j = 0; j < frameBytes / 4; j++) sum += px[j] * (j + 1);
            checksum ^= sum;
            if (sum != prevSum) changed++;
            prevSum = sum;
            double t2 = nowMs();
            cap.push_back(t1 - t0);
            rd.push_back(t2 - t1);
        }
        double total = nowMs() - start;
        auto stats = [](std::vector<double> x, const char* label) {
            if (x.empty()) { printf("%s: no samples\n", label); return; }
            std::sort(x.begin(), x.end());
            double sum = 0;
            for (double d : x) sum += d;
            printf("%-12s avg %7.2f ms  min %7.2f  p50 %7.2f  p95 %7.2f  max %7.2f\n", label, sum / x.size(),
                   x.front(), x[x.size() / 2], x[(size_t)(x.size() * 0.95)], x.back());
        };
        printf("frames: %zu ok, %d failed, %.0f ms total -> %.1f fps\n", cap.size(), fails, total,
               cap.size() * 1000.0 / total);
        stats(cap, "capture");
        stats(rd, "read");
        printf("distinct consecutive frames: %d / %zu, checksum %016" PRIx64 "\n", changed, cap.size(), checksum);
        rc = fails == 0 ? 0 : 1;
    }
done:
    closeSession(&s);
    return rc;
}
