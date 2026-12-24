plugins {
    id("com.android.application")
}

// Compiled before by scripts/android.sh.
val rustLibraries = rootDir.resolve("../target/android/jni")

android {
    namespace = "com.warren.tools.slint"
    compileSdk = 37
    defaultConfig {
        applicationId = "com.warren.tools.slint"
        minSdk = 24
        targetSdk = 37
        versionCode = 1
        versionName = providers.gradleProperty("toolsVersion").getOrElse("0.0.0")
    }
    sourceSets.getByName("main").jniLibs.directories.add(rustLibraries.path)
    buildTypes {
        getByName("release") {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles("proguard-rules.pro")
        }
    }
    packaging {
        // Compressed: the download is smaller, and the phone extracts it once.
        jniLibs.useLegacyPackaging = true
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_11
        targetCompatibility = JavaVersion.VERSION_11
    }
}
