import json
import sys


def media_pipeline(mode, request):
    import gi

    gi.require_version("Gst", "1.0")
    from gi.repository import Gst

    Gst.init(None)
    Gst.debug_set_active(False)
    source = (
        "rtspsrc name=camera protocols=tcp ! application/x-rtp,media=video "
        "! decodebin ! videoconvert ! "
    )
    if mode == "snapshot":
        output = "jpegenc snapshot=true ! filesink location=/dev/stdout"
    else:
        output = (
            "queue max-size-buffers=2 max-size-bytes=0 max-size-time=0 leaky=downstream "
            "! jpegenc quality=70 ! multipartmux boundary=frame "
            "! filesink location=/dev/stdout buffer-mode=unbuffered"
        )

    pipeline = Gst.parse_launch(source + output)
    camera = pipeline.get_by_name("camera")
    camera.set_property("location", request["location"])
    camera.set_property("user-id", "admin")
    camera.set_property("user-pw", request["password"])
    if request.get("latency_ms") is not None:
        camera.set_property("latency", request["latency_ms"])
    return Gst, pipeline


def media(mode, request):
    Gst, pipeline = media_pipeline(mode, request)
    try:
        pipeline.set_state(Gst.State.PLAYING)
        message = pipeline.get_bus().timed_pop_filtered(
            Gst.CLOCK_TIME_NONE, Gst.MessageType.ERROR | Gst.MessageType.EOS,
        )
        if message.type == Gst.MessageType.ERROR:
            error, debug = message.parse_error()
            detail = f"{error.message} {debug}"
            if "Unauthorized" in detail:
                print("Unauthorized (401)", file=sys.stderr)
            elif "Not Found" in detail:
                print("Not Found (404)", file=sys.stderr)
            elif "not-negotiated" in detail:
                print("not-negotiated", file=sys.stderr)
            else:
                print("GStreamer no pudo recibir el video.", file=sys.stderr)
            return 1
        return 0
    finally:
        pipeline.set_state(Gst.State.NULL)


if __name__ == "__main__":
    try:
        # Credentials arrive on stdin, outside arguments and environment variables.
        sys.exit(media(sys.argv[1], json.load(sys.stdin)))
    except Exception:
        print("No se pudo usar el servicio multimedia.", file=sys.stderr)
        sys.exit(1)
