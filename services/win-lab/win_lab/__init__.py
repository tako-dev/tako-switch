"""Tako Switch Windows Release Gate & Runtime Test Lab service."""

SERVICE_NAME = "tako-win-lab"
SERVICE_VERSION = "0.2.0"
APP_ORDER = ("codex", "claude", "antigravity", "dsh-tako", "workbuddy")
PATCHABLE_APPS = ("claude", "antigravity")
