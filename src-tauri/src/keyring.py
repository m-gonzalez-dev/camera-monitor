import json
import sys


def run(mode, request):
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


if __name__ == "__main__":
    try:
        # Credentials arrive on stdin, outside arguments and environment variables.
        sys.exit(run(sys.argv[1], json.load(sys.stdin)))
    except Exception:
        sys.exit(1)
