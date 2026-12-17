import json
import sys


def keyring(mode, request):
    import gi

    gi.require_version("Secret", "1")
    from gi.repository import Secret

    schema = Secret.Schema.new(
        "com.cameramonitor.app.camera",
        Secret.SchemaFlags.NONE,
        {"profile": Secret.SchemaAttributeType.STRING},
    )
    attributes = {"profile": request["profile"]}
    if mode == "store":
        if not Secret.password_store_sync(
            schema, attributes, Secret.COLLECTION_DEFAULT,
            "Monitor de cámaras", request["password"], None,
        ):
            return 1
    elif mode == "lookup":
        password = Secret.password_lookup_sync(schema, attributes, None)
        json.dump(password, sys.stdout)
    elif mode == "forget":
        Secret.password_clear_sync(schema, attributes, None)
    return 0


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


def main():
    mode = sys.argv[1]
    # Credentials arrive on a private pipe, never in arguments or environment variables.
    request = json.load(sys.stdin)
    if mode in ("snapshot", "live"):
        return media(mode, request)
    return keyring(mode, request)


if __name__ == "__main__":
    try:
        sys.exit(main())
    except Exception:
        print("No se pudo usar el servicio multimedia o el llavero del sistema.", file=sys.stderr)
        sys.exit(1)
