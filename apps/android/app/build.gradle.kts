plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

val uiAssets = tasks.register<Sync>("copyRemoteUi") {
    from("../../../ui") { include("index.html", "app.js", "styles.css", "icon.png") }
    into(layout.buildDirectory.dir("generated/web"))
}

android {
    namespace = "dev.ran.remote"
    compileSdk = 35
    defaultConfig {
        applicationId = namespace
        minSdk = 30
        targetSdk = 35
        versionCode = 8
        versionName = "0.4.0-pre.1"
        ndk { abiFilters.add("arm64-v8a") }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    kotlinOptions { jvmTarget = "17" }
    sourceSets.getByName("main") {
        assets.srcDir(layout.buildDirectory.dir("generated/web"))
        jniLibs.srcDir(layout.buildDirectory.dir("generated/remote"))
    }
}

tasks.named("preBuild") { dependsOn(uiAssets) }

dependencies {
    implementation("net.java.dev.jna:jna:5.17.0@aar")
    implementation("com.google.zxing:core:3.5.4")
    implementation("com.journeyapps:zxing-android-embedded:4.3.0@aar")
    testImplementation("junit:junit:4.13.2")
}
