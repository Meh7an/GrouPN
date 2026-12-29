import Foundation

/// A GrouPN phone's bundle as the core's own tests have it: made-up keys, and a server on this
/// device's loopback that refuses at once.
let sampleBundle = Data(
    """
    {
      "format": "groupn-bundle/2",
      "profile": {
        "peer": { "name": "phone-03", "kind": "app", "host": 13, "subnets": [], "phone_app": "groupn" },
        "wg_private_key": "\(String(repeating: "d3d3", count: 10))d3c=",
        "vless_uuid": "22222222-2222-4222-8222-222222222222",
        "server": {
          "address": "127.0.0.1",
          "reality_sni": "www.example.com",
          "reality_public_key": "\(String(repeating: "IiIi", count: 10))IiI",
          "short_id": "0123456789abcdef",
          "wg_public_key": "\(String(repeating: "RERE", count: 10))REQ=",
          "reality_port": 1
        },
        "cdn": null,
        "lan_routes": ["10.66.0.0/24"],
        "app_hosts": [13],
        "node_mtu": 60000,
        "app_mtu": 9000
      }
    }
    """.utf8)
