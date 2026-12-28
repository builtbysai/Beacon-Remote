plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

android {
    namespace = "com.beaconremote.host"
    compileSdk = 35

    buildFeatures {
        // BuildConfig.DEBUG lets a debug build, and only a debug build, reach a local test server through `adb reverse`.
        buildConfig = true
    }

    defaultConfig {
        applicationId = "com.beaconremote.host"
        minSdk = 26
        targetSdk = 35
        // Set by scripts/Beacon-Android.ps1, so that each release is newer than the last.
        versionCode = (findProperty("beaconVersionCode") as String?)?.toInt() ?: 1
        versionName = "0.1.0" + ((findProperty("beaconCommit") as String?)?.let { "-$it" } ?: "")
        // Push (ADR 0091): four public values from the owner's google-services.json, kept outside the repository. Without
        // the file (CI, someone else's build) they are empty and the app has no push.
        val firebase = System.getenv("BEACON_PRIVATE_DIR")?.let { file("$it/remote/firebase/google-services.json") }?.takeIf { it.isFile }
            ?.let { groovy.json.JsonSlurper().parse(it) as Map<*, *> }
        val google = firebase?.get("project_info") as Map<*, *>?
        val client = (firebase?.get("client") as List<*>?)?.map { it as Map<*, *> }?.single {
            ((it["client_info"] as Map<*, *>)["android_client_info"] as Map<*, *>)["package_name"] == "com.beaconremote.host"
        }
        val appId = (client?.get("client_info") as Map<*, *>?)?.get("mobilesdk_app_id")
        val apiKey = ((client?.get("api_key") as List<*>?)?.first() as Map<*, *>?)?.get("current_key")
        buildConfigField("String", "FIREBASE_APP_ID", "\"${appId ?: ""}\"")
        buildConfigField("String", "FIREBASE_API_KEY", "\"${apiKey ?: ""}\"")
        buildConfigField("String", "FIREBASE_PROJECT", "\"${google?.get("project_id") ?: ""}\"")
        buildConfigField("String", "FIREBASE_SENDER", "\"${google?.get("project_number") ?: ""}\"")
        testInstrumentationRunner = when {
            project.findProperty("beaconReadText") == "true" -> "com.beaconremote.host.ReadTextBenchmark"
            project.findProperty("beaconUiReview") == "true" -> "com.beaconremote.host.UiLayoutAcceptance"
            else -> "com.beaconremote.host.ScreenshotAcceptance"
        }
    }

    // A release build is signed only when the key is supplied through the environment (scripts/Beacon-Android.ps1);
    // the key and its password never live in the repository.
    val releaseKey = System.getenv("BEACON_ANDROID_KEYSTORE")
    signingConfigs {
        if (releaseKey != null) {
            create("release") {
                storeFile = file(releaseKey)
                storePassword = System.getenv("BEACON_ANDROID_STORE_PASSWORD")
                keyAlias = "beacon"
                keyPassword = System.getenv("BEACON_ANDROID_STORE_PASSWORD")
            }
        }
    }
    buildTypes {
        debug {
            // A side-by-side test copy for a phone that already has the real app, which a debug build must never replace:
            // ./gradlew -PlabSuffix=.lab :app:assembleDebug. Without the property the debug build is unchanged.
            (project.findProperty("labSuffix") as String?)?.let { applicationIdSuffix = it }
        }
        release {
            isMinifyEnabled = false
            if (releaseKey != null) signingConfig = signingConfigs.getByName("release")
        }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    kotlinOptions {
        jvmTarget = "17"
    }
    lint {
        // The host is sideloaded for now; Play-only checks do not apply.
        disable += "ForegroundServicePermission"
    }
}

dependencies {
    implementation("androidx.core:core-ktx:1.15.0")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.10.2")
    implementation("com.squareup.okhttp3:okhttp:4.12.0")
    implementation("com.google.crypto.tink:tink-android:1.15.0")
    implementation("io.github.webrtc-sdk:android:144.7559.08")
    // Scans the pairing QR code without needing the camera permission; Google Play services does the camera part.
    implementation("com.google.android.gms:play-services-code-scanner:16.1.0")
    // Reads text in a picture on the phone itself (ADR 0092). Google Play services holds the model: inside the app it
    // would add 43 MB.
    implementation("com.google.android.gms:play-services-mlkit-text-recognition:19.0.2")
    // Wakes the sleeping app for a request (ADR 0091). Messaging only: no analytics.
    implementation("com.google.firebase:firebase-messaging:26.0.3")
    // Crash reports, only when the person switched them on (ADR 0098). Without Google's build plugin: the code is not
    // renamed, so a report is readable as it is. Do not update: from 21.1.0 it uploads a copy of the app's memory when
    // that runs out, which can hold the screen and keys, and documents no switch for it.
    //noinspection GradleDependency
    implementation("com.google.firebase:firebase-crashlytics:20.0.6")
    testImplementation("junit:junit:4.13.2")
}
