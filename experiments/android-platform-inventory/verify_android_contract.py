import re
import subprocess
import xml.etree.ElementTree as ET
from pathlib import Path


ROOT = Path(__file__).resolve().parents[2]
ANDROID = ROOT / "android"
NAMESPACE = "{http://schemas.android.com/apk/res/android}"
PACKAGE = "io/github/starsinc1708/mediadeka"


def verify(condition, detail):
    if not condition:
        raise AssertionError(detail)


def source(module, name):
    branch = f"{PACKAGE}/tv" if module == "tv" else PACKAGE
    return (ANDROID / module / "src/main/java" / branch / f"{name}.kt").read_text()


def contains(text, patterns, description):
    for pattern in patterns:
        verify(pattern in text, f"{description}: {pattern!r} missing")


def module_contract(module, package, launcher, category, service):
    gradle = (ANDROID / module / "build.gradle.kts").read_text()
    contains(gradle, (f'applicationId = "{package}"', 'minSdk = 26',
                     'compileSdk = 36', 'targetSdk = 36', 'media3Version = "1.9.4"',
                     'media3-exoplayer', 'media3-session', 'shared-ui/src/main/java'), module)
    verify("org.jetbrains.kotlin.plugin.compose" not in gradle, f"{module}: review UI toolkit")
    root = ET.parse(ANDROID / module / "src/main/AndroidManifest.xml").getroot()
    app = root.find("application")
    acts = [item for item in app.findall("activity")
            if item.get(NAMESPACE + "name") == launcher]
    verify(len(acts) == 1, f"{module}: unique launcher")
    verify(category in {item.get(NAMESPACE + "name") for item in
                        acts[0].findall("intent-filter/category")}, f"{module}: launcher category")
    services = [item for item in app.findall("service")
                if item.get(NAMESPACE + "name") == service]
    verify(len(services) == 1, f"{module}: unique playback service")
    verify(services[0].get(NAMESPACE + "exported") == "false", f"{module}: private service")
    verify(services[0].get(NAMESPACE + "foregroundServiceType") == "mediaPlayback",
           f"{module}: foreground playback declaration")
    return gradle, root, app


contains((ANDROID / "settings.gradle.kts").read_text(), ('include(":app", ":tv")',), "Gradle")
phone_gradle, phone_manifest, _ = module_contract(
    "app", "io.github.starsinc1708.mediadeka", ".MainActivity",
    "android.intent.category.LAUNCHER", ".PlaybackService",
)
tv_gradle, tv_manifest, tv_app = module_contract(
    "tv", "io.github.starsinc1708.mediadeka.tv", ".TvActivity",
    "android.intent.category.LEANBACK_LAUNCHER", ".TvPlaybackService",
)
verify(tv_app.get(NAMESPACE + "allowBackup") == "false", "TV: backup boundary")
for feature, required in (("android.software.leanback", "true"),
                          ("android.hardware.touchscreen", "false")):
    verify(any(item.get(NAMESPACE + "name") == feature
               and item.get(NAMESPACE + "required") == required
               for item in tv_manifest.findall("uses-feature")), f"TV: {feature}")
verify(any(item.get(NAMESPACE + "name") == "android.permission.READ_MEDIA_AUDIO"
           for item in phone_manifest.findall("uses-permission")), "phone: MediaStore grant")
verify("play-services-cast-framework" in phone_gradle and
       "play-services-cast-framework" not in tv_gradle, "Cast only on phone")
verify("media3-datasource-okhttp" in tv_gradle and
       "media3-datasource-okhttp" not in phone_gradle, "TV owns Jellyfin HTTP playback")

contains(source("app", "LocalLibrary"), ('data class LocalTrack(', 'AudioMedia.IS_MUSIC',
         'ContentUris.withAppendedId(volumeUri, id)', '.setMediaId(uri.toString())'), "phone model")
contains(source("app", "PlaybackService"), ('MediaSessionService()', 'CastPlaybackPlayer(',
         'MediaStore.AUTHORITY', 'controller.uid == Process.myUid()', 'isLocalAudio(it)',
         'SessionCommands.EMPTY, transportCommands'), "phone input and command scope")
contains(source("tv", "JellyfinClient"), ('data class JellyfinTrack(',
         '.addQueryParameter("includeItemTypes", "Audio")', 'row.text("Type") != "Audio"',
         '.header("Authorization", authorization(', 'matchesJellyfinStream(session.baseUrl',
         '.followRedirects(false)'), "TV input and request boundary")
contains(source("tv", "TvPlaybackService"), ('player.clearMediaItems()', 'player.stop()',
         'SessionCommands.EMPTY, transportCommands', 'isStreamUri(session, it)'), "TV playback")
contains(source("tv", "JellyfinSessionStore"), ('noBackupFilesDir', 'AES/GCM/NoPadding',
         'AndroidKeyStore', 'AtomicFile('), "TV session storage")
contains(source("tv", "TvUi"), ('KEYCODE_DPAD_CENTER', 'focusMemory'), "TV focus implementation")

patterns = re.compile(r"\b(SQLiteOpenHelper|RoomDatabase|DownloadService|CatalogId|MusicScope|ExoPlayer\.Builder)\b")
for module, expected_player in (("app", "PlaybackService.kt"), ("tv", "TvPlaybackService.kt")):
    all_files = (ANDROID / module / "src/main/java").rglob("*.kt")
    hits = {key: set() for key in ("SQLiteOpenHelper", "RoomDatabase", "DownloadService",
                                   "CatalogId", "MusicScope", "ExoPlayer.Builder")}
    for path in all_files:
        for match in patterns.finditer(path.read_text()):
            hits[match[0]].add(path.name)
    verify(hits.pop("ExoPlayer.Builder") == {expected_player}, f"{module}: player construction")
    verify(not any(hits.values()), f"{module}: review new persistence, download or scope paths: {hits}")
sha = subprocess.check_output(["git", "-C", str(ROOT), "rev-parse", "--short=8", "HEAD"],
                              text=True).strip()
print(f"{sha}: static Android/TV module, media model, launcher and session boundaries verified")
print("No Android/TV APK, Gradle task, emulator/device, service request or native result.")
