use astrobox_ng_wit::exports::astrobox::psys_plugin_v4::event::{self, EventType};
use astrobox_ng_wit::exports::astrobox::psys_plugin_v4::lifecycle;

pub mod logger;
pub mod push;
pub mod ui;

struct HuanjianGalleryPlugin;

impl lifecycle::Guest for HuanjianGalleryPlugin {
    async fn on_load() {
        logger::init();
        tracing::info!("Huanjian Gallery v3 plugin loaded (api_level 4)");
    }
}

impl event::Guest for HuanjianGalleryPlugin {
    async fn on_event(event_type: EventType, event_payload: String) -> String {
        if matches!(event_type, EventType::InterconnectMessage) {
            push::handle_interconnect_message(&event_payload).await;
        }
        String::new()
    }

    async fn on_ui_event(
        event_id: String,
        event: astrobox_ng_wit::astrobox::psys_host_v4::ui::Event,
        event_payload: String,
    ) -> String {
        ui::handle_ui_event(event, &event_id, &event_payload).await;
        String::new()
    }

    async fn on_ui_render(element_id: String) {
        ui::render_main_ui(&element_id);
    }

    async fn on_card_render(card_id: String) {
        ui::render_main_ui(&card_id);
    }
}

astrobox_ng_wit::export!(HuanjianGalleryPlugin);
