use super::system_route;

#[test]
fn every_spelling_of_the_health_url_reaches_the_same_route() {
    for health in [
        "http://h:1/system/health",
        "http://h:1/system/health/",
        "http://h:1/system/health//",
        "http://h:1/system/identity",
        "http://h:1/system",
        "http://h:1/system/",
        "http://h:1",
        "http://h:1/",
    ] {
        assert_eq!(
            system_route(health, "version"),
            "http://h:1/system/version",
            "{health}"
        );
    }
    assert_eq!(
        system_route("http://h:1/proxy/system/health", "peers"),
        "http://h:1/proxy/system/peers"
    );
}
