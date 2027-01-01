LOCAL_PATH := $(call my-dir)

include $(CLEAR_VARS)

LOCAL_MODULE    := native-lib
LOCAL_SRC_FILES := native.cpp
LOCAL_CPP_EXTENSION := .cpp
LOCAL_CPPFLAGS  += -std=c++17 -O2

include $(BUILD_SHARED_LIBRARY)

APP_ABI := armeabi-v7a arm64-v8a
APP_PLATFORM := android-24
APP_STL := c++_shared
