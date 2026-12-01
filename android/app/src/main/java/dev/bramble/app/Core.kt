package dev.bramble.app

/** JNI surface of crates/bramble-core (libbramble_core.so). All JSON is serde's form of bramble-proto. */
object Core {
    init { System.loadLibrary("bramble_core") }

    /** "" on success, else the error. `token` is the one-time pairing token or "". */
    external fun connect(dir: String, server: String, token: String, name: String): String
    /** Send a ClientMsg as JSON, e.g. {"AttachTmux":{"name":"x"}}. "" on success. */
    external fun send(json: String): String
    /** Next ServerMsg (or {"Conn":{..}}) as JSON; null after `ms`. */
    external fun poll(ms: Long): String?
    /** Tunnel the VM's 127.0.0.1:vmPort to a local port; -1 on failure. */
    external fun forward(port: Int): Int
    external fun deviceId(dir: String): String
}
