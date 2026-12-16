#!/bin/sh
set -eu

export MAVEN_OPTS="${MAVEN_OPTS:-} -Dgpg.keyname=DD79135E26B949A4F60E9CF0C5A25902F4B38B7E"

deploy_central() {
    pom=$1
    if [ -n "${GPG_PASSPHRASE:-}" ]; then
        mvn -Dgpg.passphrase="$GPG_PASSPHRASE" -f "$pom" -Pcentral deploy
    else
        mvn -f "$pom" -Pcentral deploy
    fi
}

cargo build --release -p czarlib
deploy_central bindings/jzarlib-ffm/pom.xml
sh bindings/jzarlib-jni/build-native.sh --skip-czarlib-build
deploy_central bindings/jzarlib-jni/pom.xml