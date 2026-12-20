use model_wire::rig;

#[test]
fn the_wire_adapter_passes_the_three_suites() {
    rig::suites(&rig::sound);
}
