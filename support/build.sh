#!/bin/bash
# Собирает Java-часть движка в support/support.dex: java/ — замены нативных методов libcore, app/ — службы системы для приложений.
# Нужны JDK и r8.jar (JAVA_HOME_DROID, R8_JAR) и HIDDEN_JAR — подписи классов framework.jar (`cargo run --example dexstub`), в репо их нет.
# stubs/ — подписи системных классов для java/, в DEX не попадают.
set -e
cd "$(dirname "$0")"
D=${WINROID_TOOLS:-$HOME/winroid-tools}; J=${JAVA_HOME_DROID:-$D/jdk/Contents/Home}; R=${R8_JAR:-$D/tools/r8.jar}; H=${HIDDEN_JAR:-$D/hidden.jar}; W=$(mktemp -d)
trap 'rm -rf "$W"' EXIT
mkdir $W/s $W/c $W/o
"$J/bin/javac" -nowarn -source 8 -target 8 -Xlint:-options -d $W/s $(find stubs -name '*.java')
"$J/bin/javac" -nowarn -source 8 -target 8 -Xlint:-options -cp $W/s -d $W/c $(find java -name '*.java')
"$J/bin/javac" -nowarn --release 8 -Xlint:-options -Xmaxerrs ${ERRS:-30} -cp "$H" -d $W/c $(find app -name '*.java') 2>&1 | grep -v '^Note' || true
[ -f $W/c/droid/App.class ]
"$J/bin/java" -cp "$R" com.android.tools.r8.D8 --release --min-api 30 --lib "$H" --classpath $W/s --output $W/o $(find $W/c -name '*.class') 2>&1 | grep -v -E '^(Warning|Missing|The class|\s*$)' || true
cp $W/o/classes.dex support.dex
ls -la support.dex
