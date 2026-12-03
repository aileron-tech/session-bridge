/* REQ-028: #54 samples available memory and the actual project filesystem. */
#[cfg(not(windows))]
#[tokio::test]
async fn samples_actual_project_filesystem() {
    use session_bridge::usage::sampler::Sampler;

    let folder = std::env::temp_dir();
    let sampler = Sampler::new(folder.clone()).unwrap();
    let reading = sampler.headroom(&folder).await.unwrap();
    assert_eq!(reading.disk_path, folder);
    assert!(reading.memory_available > 0);
    assert!(reading.disk_free > 0);
}
