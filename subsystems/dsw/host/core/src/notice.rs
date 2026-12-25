//! The words for an app that cannot run in the sandbox: why, and that DSW can open it, where it
//! has a kernel of its own.

use dsx_base::ui_language::UiLanguage;

/// What the app asked for that no app of the sandbox gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Need {
    /// A driver, which runs in the host's kernel.
    Driver,
    /// A service, which the host runs outside of the app's container.
    Service,
}

/// A notice as the user sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub heading: String,
    pub body: &'static str,
    /// The button that opens the app in DSW.
    pub open_in_dsw: &'static str,
    pub close: &'static str,
}

/// The notice for the app `name`, in `language`.
pub fn cannot_run(language: UiLanguage, name: &str, need: Need) -> Notice {
    // The heading with `{app}` for the name, why for a driver and for a service, and the buttons.
    let [heading, driver, service, open_in_dsw, close] = match language {
        UiLanguage::English => [
            "{app} cannot run in the sandbox",
            "It installs a driver, which would run in this computer's own kernel. Open the app in \
             DSW, where it has a kernel of its own.",
            "It installs a service, which would run outside the sandbox. Open the app in DSW, \
             where it has a system of its own.",
            "Open in DSW",
            "Close",
        ],
        UiLanguage::Korean => [
            "{app}은(는) 샌드박스에서 실행할 수 없습니다",
            "이 앱은 이 컴퓨터의 커널에서 도는 드라이버를 설치합니다. 앱에 전용 커널이 있는 DSW에서 여세요.",
            "이 앱은 샌드박스 밖에서 도는 서비스를 설치합니다. 앱에 전용 시스템이 있는 DSW에서 여세요.",
            "DSW에서 열기",
            "닫기",
        ],
        UiLanguage::Japanese => [
            "{app} はサンドボックスでは実行できません",
            "このアプリは、このコンピューターのカーネルで動くドライバーをインストールします。専用のカーネルがある DSW で開いてください。",
            "このアプリは、サンドボックスの外で動くサービスをインストールします。専用のシステムがある DSW で開いてください。",
            "DSW で開く",
            "閉じる",
        ],
        UiLanguage::ChineseSimplified => [
            "{app} 无法在沙盒中运行",
            "此应用会安装在本机内核中运行的驱动程序。请在 DSW 中打开，那里有专用的内核。",
            "此应用会安装在沙盒之外运行的服务。请在 DSW 中打开，那里有专用的系统。",
            "在 DSW 中打开",
            "关闭",
        ],
        UiLanguage::ChineseTraditional => [
            "{app} 無法在沙箱中執行",
            "此應用程式會安裝在本機核心中執行的驅動程式。請在 DSW 中開啟，那裡有專用的核心。",
            "此應用程式會安裝在沙箱之外執行的服務。請在 DSW 中開啟，那裡有專用的系統。",
            "在 DSW 中開啟",
            "關閉",
        ],
        UiLanguage::Spanish => [
            "{app} no puede ejecutarse en el entorno aislado",
            "Instala un controlador, que se ejecutaría en el kernel de este equipo. Abre la \
             aplicación en DSW, donde tiene un kernel propio.",
            "Instala un servicio, que se ejecutaría fuera del entorno aislado. Abre la aplicación \
             en DSW, donde tiene un sistema propio.",
            "Abrir en DSW",
            "Cerrar",
        ],
        UiLanguage::French => [
            "{app} ne peut pas s'exécuter dans le bac à sable",
            "Cette application installe un pilote, qui s'exécuterait dans le noyau de cet \
             ordinateur. Ouvrez-la dans DSW, où elle a son propre noyau.",
            "Cette application installe un service, qui s'exécuterait hors du bac à sable. \
             Ouvrez-la dans DSW, où elle a son propre système.",
            "Ouvrir dans DSW",
            "Fermer",
        ],
        UiLanguage::German => [
            "{app} kann nicht in der Sandbox ausgeführt werden",
            "Die App installiert einen Treiber, der im Kernel dieses Computers laufen würde. \
             Öffnen Sie sie in DSW, wo sie einen eigenen Kernel hat.",
            "Die App installiert einen Dienst, der außerhalb der Sandbox laufen würde. Öffnen Sie \
             sie in DSW, wo sie ein eigenes System hat.",
            "In DSW öffnen",
            "Schließen",
        ],
        UiLanguage::PortugueseBrazil => [
            "{app} não pode ser executado na área restrita",
            "O app instala um driver, que seria executado no kernel deste computador. Abra-o no \
             DSW, onde ele tem um kernel próprio.",
            "O app instala um serviço, que seria executado fora da área restrita. Abra-o no DSW, \
             onde ele tem um sistema próprio.",
            "Abrir no DSW",
            "Fechar",
        ],
        UiLanguage::Russian => [
            "{app} не может работать в песочнице",
            "Приложение устанавливает драйвер, который работал бы в ядре этого компьютера. \
             Откройте его в DSW, где у него есть собственное ядро.",
            "Приложение устанавливает службу, которая работала бы вне песочницы. Откройте его в \
             DSW, где у него есть собственная система.",
            "Открыть в DSW",
            "Закрыть",
        ],
        UiLanguage::Italian => [
            "Impossibile eseguire {app} nella sandbox",
            "L'app installa un driver, che verrebbe eseguito nel kernel di questo computer. \
             Aprila in DSW, dove ha un kernel proprio.",
            "L'app installa un servizio, che verrebbe eseguito fuori dalla sandbox. Aprila in \
             DSW, dove ha un sistema proprio.",
            "Apri in DSW",
            "Chiudi",
        ],
        UiLanguage::Vietnamese => [
            "{app} không thể chạy trong hộp cát",
            "Ứng dụng này cài đặt một trình điều khiển, thứ sẽ chạy trong nhân của máy tính này. \
             Hãy mở ứng dụng trong DSW, nơi nó có nhân riêng.",
            "Ứng dụng này cài đặt một dịch vụ, thứ sẽ chạy bên ngoài hộp cát. Hãy mở ứng dụng \
             trong DSW, nơi nó có hệ thống riêng.",
            "Mở trong DSW",
            "Đóng",
        ],
        UiLanguage::Indonesian => [
            "{app} tidak dapat berjalan di sandbox",
            "Aplikasi ini memasang driver, yang akan berjalan di kernel komputer ini. Buka di \
             DSW, tempat aplikasi memiliki kernel sendiri.",
            "Aplikasi ini memasang layanan, yang akan berjalan di luar sandbox. Buka di DSW, \
             tempat aplikasi memiliki sistem sendiri.",
            "Buka di DSW",
            "Tutup",
        ],
        UiLanguage::Turkish => [
            "{app} korumalı alanda çalıştırılamıyor",
            "Bu uygulama, bu bilgisayarın çekirdeğinde çalışacak bir sürücü yüklüyor. Uygulamayı \
             kendi çekirdeğinin olduğu DSW'de açın.",
            "Bu uygulama, korumalı alanın dışında çalışacak bir hizmet yüklüyor. Uygulamayı kendi \
             sisteminin olduğu DSW'de açın.",
            "DSW'de aç",
            "Kapat",
        ],
    };
    Notice {
        heading: heading.replace("{app}", name),
        body: match need {
            Need::Driver => driver,
            Need::Service => service,
        },
        open_in_dsw,
        close,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn w_fr12_the_notice_names_the_app_and_offers_dsw_in_every_language() {
        for language in UiLanguage::ALL {
            let notice = cannot_run(language, "Guard", Need::Driver);
            assert!(notice.heading.contains("Guard"), "{language:?}");
            assert!(notice.open_in_dsw.contains("DSW"), "{language:?}");
            assert!(notice.body.contains("DSW") && !notice.close.is_empty());
            let service = cannot_run(language, "Guard", Need::Service);
            assert_ne!(service.body, notice.body);
            if language != UiLanguage::English {
                let english = cannot_run(UiLanguage::English, "Guard", Need::Driver);
                assert_ne!(notice.body, english.body, "{language:?}");
            }
        }
    }
}
