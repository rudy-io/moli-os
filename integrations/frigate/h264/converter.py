# Turns a stretch of Frigate's recordings into H.264 on request, for the
# browsers that cannot play H.265: GET /<camera>/<start>/<end>.mp4 (Unix
# seconds, one hour at most). The clip is read from Frigate's internal API
# and sent as fragmented MP4 while it is encoded (Intel GPU through VAAPI,
# else the CPU). Nothing is kept. GET /health says which.
#
# Runs next to Frigate, in Frigate's own image (python3, ffmpeg, VAAPI):
# see compose.example.yaml. It reads any camera from Frigate's internal API,
# so it answers only to Moli: a token shared with it (H264_TOKEN here, the
# vault's `h264_token` there), sent as `Authorization: Bearer`; without
# one it does not start. Plain HTTP: its port on the home network only,
# never exposed. Moli's side: the Frigate driver's `h264 = { url, cameras }`.
import hmac
import http.server
import os
import re
import shutil
import subprocess
import sys
import tempfile
import threading

FRIGATE = os.environ.get("FRIGATE_API", "http://frigate:5000")
PORT = int(os.environ.get("PORT", "5011"))
TOKEN = os.environ.get("H264_TOKEN", "")
MAX_SPAN = 3600
# A conversion ends after this long, finished or not (an hour of video
# takes a few minutes on a GPU): a stalled one frees its slot.
MAX_RUN_S = int(os.environ.get("MAX_RUN_S", "1800"))
# A player that stops reading (paused, gone) for this long is let go.
IDLE_S = 30
# No first bytes from ffmpeg by then: stopped. Moli has already served the
# recording as it is (it waits 20 s), the slot must not wait for nothing.
FIRST_S = 20
# Two conversions at once at most: the GPU (or the CPU) also runs the detection.
SLOTS = threading.BoundedSemaphore(2)
PATH = re.compile(r"^/([A-Za-z0-9_-]{1,64})/(\d{9,11})/(\d{9,11})\.mp4$")
FFMPEG = shutil.which("ffmpeg") or "/usr/lib/ffmpeg/7.0/bin/ffmpeg"
DEVICE = os.environ.get("VAAPI_DEVICE", "/dev/dri/renderD128")
OUT = ["-c:a", "copy", "-movflags", "frag_keyframe+empty_moov+default_base_moof", "-f", "mp4", "pipe:1"]


def vaapi_works():
    """A short VAAPI encode at start: if it fails, the CPU."""
    test = [FFMPEG, "-v", "error", "-init_hw_device", f"vaapi=va:{DEVICE}", "-filter_hw_device", "va",
            "-f", "lavfi", "-i", "testsrc2=size=320x240:rate=5", "-t", "1",
            "-vf", "format=nv12,hwupload", "-c:v", "h264_vaapi", "-f", "null", "-"]
    try:
        return subprocess.run(test, capture_output=True, timeout=30).returncode == 0
    except (OSError, subprocess.TimeoutExpired):
        return False


VAAPI = vaapi_works()


def command(url):
    if VAAPI:
        return [FFMPEG, "-v", "error", "-hwaccel", "vaapi", "-hwaccel_device", DEVICE,
                "-hwaccel_output_format", "vaapi", "-i", url,
                "-c:v", "h264_vaapi", "-b:v", "4M", "-maxrate", "6M", "-bufsize", "8M", *OUT]
    # On the CPU: behind the detection (nice), two threads each.
    nice = ["nice", "-n", "10"] if shutil.which("nice") else []
    return [*nice, FFMPEG, "-v", "error", "-i", url,
            "-c:v", "libx264", "-preset", "veryfast", "-crf", "23", "-pix_fmt", "yuv420p",
            "-threads", "2", *OUT]


class Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    server_version = "frigate-h264"
    # Each read and write on the socket: a silent client is let go.
    timeout = IDLE_S

    def do_GET(self):
        if self.path == "/health":
            return self.reply(200, b"ok vaapi\n" if VAAPI else b"ok cpu\n")
        given = self.headers.get("Authorization", "")
        if not hmac.compare_digest(given.encode(), f"Bearer {TOKEN}".encode()):
            return self.reply(401, b"token\n")
        m = PATH.match(self.path)
        if not m:
            return self.reply(404, b"unknown\n")
        camera, start, end = m.group(1), int(m.group(2)), int(m.group(3))
        if not 0 < end - start <= MAX_SPAN:
            return self.reply(400, b"one hour at most\n")
        if not SLOTS.acquire(blocking=False):
            return self.reply(503, b"busy\n")
        try:
            self.convert(f"{FRIGATE}/api/{camera}/start/{start}/end/{end}/clip.mp4")
        finally:
            SLOTS.release()

    def convert(self, url):
        # ffmpeg's errors in a file, never a pipe nobody reads while the
        # video flows (a full pipe would freeze it).
        with tempfile.TemporaryFile() as errors:
            proc = subprocess.Popen(command(url), stdout=subprocess.PIPE, stderr=errors)
            # Finished or not, killed after MAX_RUN_S: its slot comes back.
            stop = threading.Timer(MAX_RUN_S, proc.kill)
            stop.start()
            try:
                self.stream(proc, errors)
            finally:
                stop.cancel()
                if proc.poll() is None:
                    proc.kill()
                proc.wait()

    def stream(self, proc, errors):
        late = threading.Timer(FIRST_S, proc.kill)
        late.start()
        try:
            first = proc.stdout.read(64 * 1024)
        finally:
            late.cancel()
        if not first:
            proc.wait()
            errors.seek(0)
            err = errors.read()[-300:].decode(errors="replace")
            sys.stderr.write(f"failed {self.path}: {err or 'nothing after %d s' % FIRST_S}\n")
            try:
                self.reply(502, b"cannot convert\n")
            except OSError:
                self.close_connection = True
            return
        self.send_response(200)
        self.send_header("Content-Type", "video/mp4")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Transfer-Encoding", "chunked")
        self.end_headers()
        try:
            chunk = first
            while chunk:
                self.wfile.write(b"%x\r\n%s\r\n" % (len(chunk), chunk))
                chunk = proc.stdout.read(64 * 1024)
            self.wfile.write(b"0\r\n\r\n")
        except OSError:
            # The player went away, or stopped reading for IDLE_S (a
            # timeout is an OSError): stop encoding.
            self.close_connection = True

    def reply(self, status, body):
        self.send_response(status)
        self.send_header("Content-Type", "text/plain; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, fmt, *args):
        sys.stderr.write("%s %s\n" % (self.address_string(), fmt % args))


if __name__ == "__main__":
    if len(TOKEN) < 16:
        sys.exit("frigate-h264: H264_TOKEN missing or too short (16 characters at least), "
                 "the same as Moli's h264_token")
    sys.stderr.write(f"frigate-h264: port {PORT}, {'VAAPI' if VAAPI else 'CPU'}\n")
    http.server.ThreadingHTTPServer(("0.0.0.0", PORT), Handler).serve_forever()
