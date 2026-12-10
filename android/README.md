# 无悔 for Android

The Compose application reads its palette, metrics, motion and words from the shared design assets. The game, seats, series, history and analysis use the generated app contract. No game rules are implemented here.

## Build

Use JDK 21, the Android SDK, NDK 28.2.13676358 and the Rust targets aarch64-linux-android and x86_64-linux-android with cargo-ndk. From the repository root:

```powershell
& ./android/kernel.ps1
Set-Location android
./gradlew.bat :app:assembleDebug :app:assembleRelease
```

Both APKs contain both native libraries. Generated bindings and build output are not tracked. Pass the owner signing properties at release time if needed; without them the release build uses the debug signing configuration.

## Device acceptance

Install the debug and instrumentation APKs on one API 36 emulator. Run the full gameplay test:

```powershell
./gradlew.bat :app:assembleDebugAndroidTest
adb install -r app/build/outputs/apk/debug/app-debug.apk
adb install -r app/build/outputs/apk/androidTest/debug/app-debug-androidTest.apk
adb shell am instrument -w -e class 'top.hicancan.verum.PlayThrough#physicalGames' top.hicancan.verum.test/androidx.test.runner.AndroidJUnitRunner
```

This plays a person against the native Verum seat using the visible legal-square controls, plays two native Verum seats to a natural finish, checks a paired series, and exports the original game records into the debug application's private files. The optional remote test takes an explicitly chosen WebSocket URL; the optional import test takes the name of a system-picker game fixture with 54 plies where H8 forces a pass. These tests do not adjudicate a missing reply as a board outcome.
