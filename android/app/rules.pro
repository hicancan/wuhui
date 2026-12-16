-keep class com.sun.jna.** { *; }
-keep interface com.sun.jna.** { *; }
-keep class top.hicancan.wuhui.Uniffi* { *; }
-keep interface top.hicancan.wuhui.Uniffi* { *; }
-keep class top.hicancan.wuhui.** extends com.sun.jna.Structure { *; }
-keep interface top.hicancan.wuhui.** extends com.sun.jna.Callback { *; }

# Desktop-only signatures on the cross-platform JNA class.
-dontwarn java.awt.Component
-dontwarn java.awt.GraphicsEnvironment
-dontwarn java.awt.HeadlessException
-dontwarn java.awt.Window
