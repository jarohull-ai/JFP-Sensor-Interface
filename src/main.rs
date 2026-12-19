use chrono::Utc;
use jfp_sensor_interface::{Atom, AtomAuth, AtomMetadata, JfpBox, ProofChain, SpatialPayload};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let atom = Atom::new(
        Utc::now(),
        SpatialPayload {
            pos: [12.5, -4.0, 1.25],
            vector: [0.0, 0.0, 1.0],
            label: "camera:dummy-frame-001".into(),
        },
        AtomMetadata {
            confidence: 0.92,
            source_id: "camera:dummy".into(),
            noise: 0.03,
        },
        AtomAuth {
            signature: "00".repeat(32),
        },
    )?;

    let accepted = JfpBox::default().accept(atom)?;
    let proof_path = std::env::temp_dir().join("jfp-sensor-interface-proof.jsonl");
    let mut chain = ProofChain::new(&proof_path, "0".repeat(64));
    let proof = chain.append_atom(&accepted)?;

    println!("JFP frame:\n{}", accepted.to_jfp_frame()?);
    println!("proof entry: {}", serde_json::to_string_pretty(&proof)?);
    println!("proof log: {}", proof_path.display());
    Ok(())
}
