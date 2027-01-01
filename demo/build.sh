#!/bin/bash
# Builds demo.apk. ANDROID_HOME — the Android SDK with build-tools and platforms/android-30, JAVA_HOME — a JDK.
set -e; cd "$(dirname "$0")"
B=${BUILD_TOOLS:-$(ls -d "$ANDROID_HOME"/build-tools/* | tail -1)}; A=${ANDROID_JAR:-$ANDROID_HOME/platforms/android-30/android.jar}; J=${JAVA_HOME:+$JAVA_HOME/bin/}; W=$(mktemp -d); trap 'rm -rf "$W"' EXIT
mkdir "$W/c"; "$B/aapt2" compile --dir res -o "$W/res.zip"; "$B/aapt2" link -I "$A" --manifest AndroidManifest.xml -o "$W/u.apk" "$W/res.zip"
"${J}javac" -nowarn --release 8 -Xlint:-options -cp "$A" -d "$W/c" $(find src -name '*.java')
"${J}java" -cp "${R8_JAR:-$B/lib/d8.jar}" com.android.tools.r8.D8 --release --min-api 26 --lib "$A" --output "$W" $(find "$W/c" -name '*.class')
(cd "$W" && zip -q u.apk classes.dex); "$B/zipalign" -f 4 "$W/u.apk" "$W/a.apk"
"${J}keytool" -genkeypair -keystore "$W/k.jks" -storepass 123456 -keyalg RSA -dname CN=demo -validity 9999 -alias a 2>/dev/null
"$B/apksigner" sign --ks "$W/k.jks" --ks-pass pass:123456 --v4-signing-enabled false --out demo.apk "$W/a.apk"; ls -la demo.apk
