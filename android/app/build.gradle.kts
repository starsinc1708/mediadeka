plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

android {
    namespace = "io.github.starsinc1708.mediadeka"
    compileSdk = 36

    defaultConfig {
        applicationId = "io.github.starsinc1708.mediadeka"
        minSdk = 26
        targetSdk = 36
        versionCode = 1
        versionName = "0.1.0"
    }

    sourceSets.getByName("main") {
        java.srcDir("../shared-ui/src/main/java")
        res.srcDir("../shared-ui/src/main/res")
        assets.srcDir("../shared-ui/src/main/assets")
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

kotlin {
    compilerOptions {
        jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17)
    }
}

dependencies {
    val media3Version = "1.9.4"
    implementation("androidx.appcompat:appcompat:1.7.1")
    implementation("androidx.media3:media3-exoplayer:$media3Version")
    implementation("androidx.media3:media3-session:$media3Version")
    implementation("com.google.android.gms:play-services-cast-framework:22.1.0")
    testImplementation("junit:junit:4.13.2")
}
