#[cfg(target_os = "android")]
mod app;
#[cfg(any(target_os = "android", test))]
mod laptops;
