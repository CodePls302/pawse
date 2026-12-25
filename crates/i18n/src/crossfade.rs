use crate::SharedString;

use super::{Lang, active};

named! {
    pub struct CrossfadeStrings {
        pub title: SharedString,
        pub about: SharedString,
        pub length: SharedString,
        pub length_desc: SharedString,
        pub off: SharedString,
        pub seconds_unit: SharedString,
        pub keep_albums: SharedString,
        pub keep_albums_desc: SharedString,
    }
}

pub fn crossfade_strings() -> &'static CrossfadeStrings {
    for_lang(active())
}

fn for_lang(lang: Lang) -> &'static CrossfadeStrings {
    match lang {
        Lang::En => &EN,
        Lang::Es => &ES,
        Lang::Zh => &ZH,
        Lang::Pt => &PT,
        Lang::Ru => &RU,
        Lang::Ja => &JA,
        Lang::De => &DE,
        Lang::Fr => &FR,
        Lang::Ko => &KO,
        Lang::It => &IT,
        Lang::Tr => &TR,
        Lang::Pl => &PL,
        Lang::Nl => &NL,
        Lang::Uk => &UK,
        Lang::Vi => &VI,
        Lang::Id => &ID,
        Lang::Th => &TH,
        Lang::Cs => &CS,
        Lang::Sv => &SV,
        Lang::Hi => &HI,
    }
}

static EN: CrossfadeStrings = CrossfadeStrings {
    title: SharedString::new_static("Crossfade"),
    about: SharedString::new_static(
        "The end of a track fades out while the next one fades in. Only on this computer: AirPlay, Chromecast and DLNA devices, exclusive mode and repeat one keep the usual gapless change.",
    ),
    length: SharedString::new_static("Crossfade length"),
    length_desc: SharedString::new_static(
        "How long the two tracks overlap. Short tracks get a shorter fade.",
    ),
    off: SharedString::new_static("Off"),
    seconds_unit: SharedString::new_static("s"),
    keep_albums: SharedString::new_static("Keep albums gapless"),
    keep_albums_desc: SharedString::new_static(
        "No crossfade from a track to the next one on the same album, so live and concept albums play as recorded.",
    ),
};

static ES: CrossfadeStrings = CrossfadeStrings {
    title: SharedString::new_static("Fundido entre pistas"),
    about: SharedString::new_static(
        "El final de una pista se desvanece mientras la siguiente aparece. Solo en este ordenador: los dispositivos AirPlay, Chromecast y DLNA, el modo exclusivo y la repetición de una pista mantienen el cambio sin pausas habitual.",
    ),
    length: SharedString::new_static("Duración del fundido"),
    length_desc: SharedString::new_static(
        "Cuánto tiempo se superponen las dos pistas. Las pistas cortas reciben un fundido más corto.",
    ),
    off: SharedString::new_static("Desactivado"),
    seconds_unit: SharedString::new_static("s"),
    keep_albums: SharedString::new_static("Álbumes sin pausas"),
    keep_albums_desc: SharedString::new_static(
        "Sin fundido de una pista a la siguiente del mismo álbum, para que los álbumes en directo y conceptuales suenen como se grabaron.",
    ),
};

static ZH: CrossfadeStrings = CrossfadeStrings {
    title: SharedString::new_static("交叉淡入淡出"),
    about: SharedString::new_static(
        "曲目结尾逐渐淡出，同时下一首逐渐淡入。仅在这台电脑上生效：AirPlay、Chromecast 和 DLNA 设备、独占模式以及单曲循环仍使用通常的无缝切换。",
    ),
    length: SharedString::new_static("淡入淡出时长"),
    length_desc: SharedString::new_static("两首曲目重叠的时长。较短的曲目会使用更短的过渡。"),
    off: SharedString::new_static("关闭"),
    seconds_unit: SharedString::new_static("秒"),
    keep_albums: SharedString::new_static("专辑保持无缝"),
    keep_albums_desc: SharedString::new_static(
        "同一专辑中相邻的曲目之间不做淡入淡出，现场专辑和概念专辑按录制原样播放。",
    ),
};

static PT: CrossfadeStrings = CrossfadeStrings {
    title: SharedString::new_static("Crossfade"),
    about: SharedString::new_static(
        "O final de uma faixa diminui enquanto a próxima começa a soar. Só neste computador: dispositivos AirPlay, Chromecast e DLNA, o modo exclusivo e repetir uma mantêm a troca sem pausas de sempre.",
    ),
    length: SharedString::new_static("Duração do crossfade"),
    length_desc: SharedString::new_static(
        "Por quanto tempo as duas faixas se sobrepõem. Faixas curtas recebem uma transição mais curta.",
    ),
    off: SharedString::new_static("Desligado"),
    seconds_unit: SharedString::new_static("s"),
    keep_albums: SharedString::new_static("Álbuns sem pausas"),
    keep_albums_desc: SharedString::new_static(
        "Sem crossfade entre faixas seguidas do mesmo álbum, para que álbuns ao vivo e conceituais toquem como foram gravados.",
    ),
};

static RU: CrossfadeStrings = CrossfadeStrings {
    title: SharedString::new_static("Плавный переход"),
    about: SharedString::new_static(
        "Конец трека затихает, пока следующий плавно нарастает. Только на этом компьютере: на AirPlay, Chromecast и DLNA, в монопольном режиме и при повторе одного трека треки сменяются как обычно, без паузы.",
    ),
    length: SharedString::new_static("Длина перехода"),
    length_desc: SharedString::new_static(
        "Сколько звучат оба трека одновременно. У коротких треков переход короче.",
    ),
    off: SharedString::new_static("Выкл."),
    seconds_unit: SharedString::new_static("с"),
    keep_albums: SharedString::new_static("Альбомы без переходов"),
    keep_albums_desc: SharedString::new_static(
        "Между соседними треками одного альбома перехода нет: концертные и концептуальные альбомы звучат так, как записаны.",
    ),
};

static JA: CrossfadeStrings = CrossfadeStrings {
    title: SharedString::new_static("クロスフェード"),
    about: SharedString::new_static(
        "トラックの終わりがフェードアウトし、同時に次のトラックがフェードインします。このコンピューターでのみ有効です。AirPlay、Chromecast、DLNA デバイス、排他モード、1 曲リピートでは通常のギャップレス再生のままです。",
    ),
    length: SharedString::new_static("クロスフェードの長さ"),
    length_desc: SharedString::new_static(
        "2 つのトラックが重なる時間です。短いトラックではフェードも短くなります。",
    ),
    off: SharedString::new_static("オフ"),
    seconds_unit: SharedString::new_static("秒"),
    keep_albums: SharedString::new_static("アルバムはギャップレスのまま"),
    keep_albums_desc: SharedString::new_static(
        "同じアルバムの続くトラック同士はクロスフェードしないので、ライブ盤やコンセプトアルバムは録音どおりに再生されます。",
    ),
};

static DE: CrossfadeStrings = CrossfadeStrings {
    title: SharedString::new_static("Überblenden"),
    about: SharedString::new_static(
        "Das Ende eines Titels wird ausgeblendet, während der nächste eingeblendet wird. Nur auf diesem Computer: AirPlay-, Chromecast- und DLNA-Geräte, der exklusive Modus und das Wiederholen eines Titels behalten den üblichen lückenlosen Wechsel.",
    ),
    length: SharedString::new_static("Dauer der Überblendung"),
    length_desc: SharedString::new_static(
        "Wie lange sich die beiden Titel überlappen. Kurze Titel bekommen eine kürzere Blende.",
    ),
    off: SharedString::new_static("Aus"),
    seconds_unit: SharedString::new_static("s"),
    keep_albums: SharedString::new_static("Alben lückenlos lassen"),
    keep_albums_desc: SharedString::new_static(
        "Keine Überblendung zwischen aufeinanderfolgenden Titeln desselben Albums, damit Live- und Konzeptalben wie aufgenommen klingen.",
    ),
};

static FR: CrossfadeStrings = CrossfadeStrings {
    title: SharedString::new_static("Fondu enchaîné"),
    about: SharedString::new_static(
        "La fin d'un morceau s'estompe pendant que le suivant monte. Sur cet ordinateur uniquement : les appareils AirPlay, Chromecast et DLNA, le mode exclusif et la répétition d'un morceau gardent l'enchaînement sans blanc habituel.",
    ),
    length: SharedString::new_static("Durée du fondu"),
    length_desc: SharedString::new_static(
        "Pendant combien de temps les deux morceaux se chevauchent. Les morceaux courts ont un fondu plus court.",
    ),
    off: SharedString::new_static("Désactivé"),
    seconds_unit: SharedString::new_static("s"),
    keep_albums: SharedString::new_static("Albums sans blancs"),
    keep_albums_desc: SharedString::new_static(
        "Pas de fondu entre deux morceaux qui se suivent sur le même album, pour que les albums live et concept sonnent comme enregistrés.",
    ),
};

static KO: CrossfadeStrings = CrossfadeStrings {
    title: SharedString::new_static("크로스페이드"),
    about: SharedString::new_static(
        "트랙의 끝이 서서히 작아지는 동안 다음 트랙이 서서히 커집니다. 이 컴퓨터에서만 적용됩니다. AirPlay, Chromecast, DLNA 기기, 독점 모드, 한 곡 반복에서는 평소처럼 끊김 없이 넘어갑니다.",
    ),
    length: SharedString::new_static("크로스페이드 길이"),
    length_desc: SharedString::new_static(
        "두 트랙이 겹치는 시간입니다. 짧은 트랙은 더 짧게 전환됩니다.",
    ),
    off: SharedString::new_static("끄기"),
    seconds_unit: SharedString::new_static("초"),
    keep_albums: SharedString::new_static("앨범은 끊김 없이 유지"),
    keep_albums_desc: SharedString::new_static(
        "같은 앨범에서 이어지는 트랙 사이에는 크로스페이드하지 않아 라이브 앨범과 콘셉트 앨범이 녹음된 그대로 재생됩니다.",
    ),
};

static IT: CrossfadeStrings = CrossfadeStrings {
    title: SharedString::new_static("Dissolvenza incrociata"),
    about: SharedString::new_static(
        "La fine di un brano sfuma mentre il successivo entra. Solo su questo computer: i dispositivi AirPlay, Chromecast e DLNA, la modalità esclusiva e la ripetizione di un brano mantengono il solito passaggio senza pause.",
    ),
    length: SharedString::new_static("Durata della dissolvenza"),
    length_desc: SharedString::new_static(
        "Per quanto tempo i due brani si sovrappongono. I brani brevi hanno una dissolvenza più breve.",
    ),
    off: SharedString::new_static("Disattivata"),
    seconds_unit: SharedString::new_static("s"),
    keep_albums: SharedString::new_static("Album senza pause"),
    keep_albums_desc: SharedString::new_static(
        "Nessuna dissolvenza tra brani consecutivi dello stesso album, così gli album live e concept suonano come sono stati registrati.",
    ),
};

static TR: CrossfadeStrings = CrossfadeStrings {
    title: SharedString::new_static("Çapraz geçiş"),
    about: SharedString::new_static(
        "Bir parçanın sonu kısılırken sonraki parça yavaşça yükselir. Yalnızca bu bilgisayarda: AirPlay, Chromecast ve DLNA cihazları, özel mod ve tek parçayı tekrarlama her zamanki boşluksuz geçişi korur.",
    ),
    length: SharedString::new_static("Geçiş süresi"),
    length_desc: SharedString::new_static(
        "İki parçanın ne kadar süre üst üste çalacağı. Kısa parçalarda geçiş de kısalır.",
    ),
    off: SharedString::new_static("Kapalı"),
    seconds_unit: SharedString::new_static("sn"),
    keep_albums: SharedString::new_static("Albümler boşluksuz kalsın"),
    keep_albums_desc: SharedString::new_static(
        "Aynı albümde art arda gelen parçalar arasında çapraz geçiş yapılmaz; canlı ve konsept albümler kaydedildiği gibi çalar.",
    ),
};

static PL: CrossfadeStrings = CrossfadeStrings {
    title: SharedString::new_static("Przenikanie"),
    about: SharedString::new_static(
        "Koniec utworu cichnie, a następny płynnie się pojawia. Tylko na tym komputerze: urządzenia AirPlay, Chromecast i DLNA, tryb wyłączny i powtarzanie jednego utworu zachowują zwykłe przejście bez przerwy.",
    ),
    length: SharedString::new_static("Długość przenikania"),
    length_desc: SharedString::new_static(
        "Jak długo oba utwory grają jednocześnie. Krótkie utwory dostają krótsze przejście.",
    ),
    off: SharedString::new_static("Wył."),
    seconds_unit: SharedString::new_static("s"),
    keep_albums: SharedString::new_static("Albumy bez przerw"),
    keep_albums_desc: SharedString::new_static(
        "Bez przenikania między kolejnymi utworami tego samego albumu, żeby albumy koncertowe i koncepcyjne brzmiały tak, jak je nagrano.",
    ),
};

static NL: CrossfadeStrings = CrossfadeStrings {
    title: SharedString::new_static("Crossfade"),
    about: SharedString::new_static(
        "Het einde van een nummer vervaagt terwijl het volgende opkomt. Alleen op deze computer: AirPlay-, Chromecast- en DLNA-apparaten, de exclusieve modus en één nummer herhalen houden de gewone naadloze overgang.",
    ),
    length: SharedString::new_static("Lengte van de crossfade"),
    length_desc: SharedString::new_static(
        "Hoelang de twee nummers elkaar overlappen. Korte nummers krijgen een kortere overgang.",
    ),
    off: SharedString::new_static("Uit"),
    seconds_unit: SharedString::new_static("s"),
    keep_albums: SharedString::new_static("Albums naadloos houden"),
    keep_albums_desc: SharedString::new_static(
        "Geen crossfade tussen opeenvolgende nummers van hetzelfde album, zodat live- en conceptalbums klinken zoals ze zijn opgenomen.",
    ),
};

static UK: CrossfadeStrings = CrossfadeStrings {
    title: SharedString::new_static("Плавний перехід"),
    about: SharedString::new_static(
        "Кінець треку стихає, поки наступний плавно наростає. Лише на цьому комп'ютері: на AirPlay, Chromecast і DLNA, в ексклюзивному режимі та під час повтору одного треку треки змінюються як зазвичай, без паузи.",
    ),
    length: SharedString::new_static("Тривалість переходу"),
    length_desc: SharedString::new_static(
        "Скільки часу обидва треки звучать одночасно. У коротких треків перехід коротший.",
    ),
    off: SharedString::new_static("Вимк."),
    seconds_unit: SharedString::new_static("с"),
    keep_albums: SharedString::new_static("Альбоми без переходів"),
    keep_albums_desc: SharedString::new_static(
        "Між сусідніми треками одного альбому переходу немає: концертні та концептуальні альбоми звучать так, як їх записано.",
    ),
};

static VI: CrossfadeStrings = CrossfadeStrings {
    title: SharedString::new_static("Chuyển tiếp mờ dần"),
    about: SharedString::new_static(
        "Phần cuối của một bài nhỏ dần trong khi bài tiếp theo lớn dần. Chỉ trên máy tính này: thiết bị AirPlay, Chromecast và DLNA, chế độ độc quyền và lặp lại một bài vẫn chuyển bài liền mạch như thường lệ.",
    ),
    length: SharedString::new_static("Thời lượng chuyển tiếp"),
    length_desc: SharedString::new_static(
        "Thời gian hai bài phát chồng lên nhau. Bài ngắn sẽ có chuyển tiếp ngắn hơn.",
    ),
    off: SharedString::new_static("Tắt"),
    seconds_unit: SharedString::new_static("giây"),
    keep_albums: SharedString::new_static("Giữ album liền mạch"),
    keep_albums_desc: SharedString::new_static(
        "Không chuyển tiếp mờ dần giữa các bài liền nhau trong cùng một album, để album live và album concept phát đúng như bản thu.",
    ),
};

static ID: CrossfadeStrings = CrossfadeStrings {
    title: SharedString::new_static("Crossfade"),
    about: SharedString::new_static(
        "Akhir sebuah lagu memudar sementara lagu berikutnya muncul perlahan. Hanya di komputer ini: perangkat AirPlay, Chromecast, dan DLNA, mode eksklusif, serta ulangi satu lagu tetap berpindah tanpa jeda seperti biasa.",
    ),
    length: SharedString::new_static("Durasi crossfade"),
    length_desc: SharedString::new_static(
        "Berapa lama kedua lagu saling tumpang tindih. Lagu pendek mendapat transisi yang lebih singkat.",
    ),
    off: SharedString::new_static("Mati"),
    seconds_unit: SharedString::new_static("dtk"),
    keep_albums: SharedString::new_static("Album tetap tanpa jeda"),
    keep_albums_desc: SharedString::new_static(
        "Tanpa crossfade antara lagu yang berurutan dalam album yang sama, agar album live dan album konsep terdengar seperti saat direkam.",
    ),
};

static TH: CrossfadeStrings = CrossfadeStrings {
    title: SharedString::new_static("ครอสเฟด"),
    about: SharedString::new_static(
        "ท้ายเพลงจะค่อย ๆ เบาลงขณะที่เพลงถัดไปค่อย ๆ ดังขึ้น ใช้ได้เฉพาะบนคอมพิวเตอร์นี้: อุปกรณ์ AirPlay, Chromecast และ DLNA, โหมดเอกสิทธิ์ และการเล่นซ้ำเพลงเดียวจะเปลี่ยนเพลงแบบไร้ช่องว่างตามปกติ",
    ),
    length: SharedString::new_static("ความยาวครอสเฟด"),
    length_desc: SharedString::new_static("ระยะเวลาที่สองเพลงเล่นซ้อนกัน เพลงสั้นจะได้การเปลี่ยนที่สั้นลง"),
    off: SharedString::new_static("ปิด"),
    seconds_unit: SharedString::new_static("วิ"),
    keep_albums: SharedString::new_static("อัลบั้มไร้ช่องว่าง"),
    keep_albums_desc: SharedString::new_static(
        "ไม่ครอสเฟดระหว่างเพลงที่ต่อกันในอัลบั้มเดียวกัน อัลบั้มแสดงสดและอัลบั้มคอนเซ็ปต์จึงเล่นตามที่บันทึกไว้",
    ),
};

static CS: CrossfadeStrings = CrossfadeStrings {
    title: SharedString::new_static("Prolínání"),
    about: SharedString::new_static(
        "Konec skladby se ztlumí, zatímco další se plynule zesílí. Jen na tomto počítači: zařízení AirPlay, Chromecast a DLNA, exkluzivní režim a opakování jedné skladby si ponechávají obvyklý přechod bez mezery.",
    ),
    length: SharedString::new_static("Délka prolínání"),
    length_desc: SharedString::new_static(
        "Jak dlouho se obě skladby překrývají. Krátké skladby dostanou kratší přechod.",
    ),
    off: SharedString::new_static("Vyp."),
    seconds_unit: SharedString::new_static("s"),
    keep_albums: SharedString::new_static("Alba bez mezer"),
    keep_albums_desc: SharedString::new_static(
        "Žádné prolínání mezi po sobě jdoucími skladbami stejného alba, aby koncertní a koncepční alba zněla tak, jak byla nahrána.",
    ),
};

static SV: CrossfadeStrings = CrossfadeStrings {
    title: SharedString::new_static("Övertoning"),
    about: SharedString::new_static(
        "Slutet av ett spår tonas ut medan nästa tonas in. Bara på den här datorn: AirPlay-, Chromecast- och DLNA-enheter, exklusivt läge och upprepa ett spår behåller den vanliga sömlösa övergången.",
    ),
    length: SharedString::new_static("Övertoningens längd"),
    length_desc: SharedString::new_static(
        "Hur länge de två spåren överlappar. Korta spår får en kortare övertoning.",
    ),
    off: SharedString::new_static("Av"),
    seconds_unit: SharedString::new_static("s"),
    keep_albums: SharedString::new_static("Håll album sömlösa"),
    keep_albums_desc: SharedString::new_static(
        "Ingen övertoning mellan spår som följer på varandra på samma album, så att live- och konceptalbum låter som de spelades in.",
    ),
};

static HI: CrossfadeStrings = CrossfadeStrings {
    title: SharedString::new_static("क्रॉसफ़ेड"),
    about: SharedString::new_static(
        "एक ट्रैक का अंत धीरे-धीरे धीमा होता है और अगला ट्रैक धीरे-धीरे शुरू होता है। सिर्फ़ इस कंप्यूटर पर: AirPlay, Chromecast और DLNA डिवाइस, एक्सक्लूसिव मोड और एक ट्रैक दोहराने पर सामान्य बिना-अंतराल बदलाव ही रहता है।",
    ),
    length: SharedString::new_static("क्रॉसफ़ेड की अवधि"),
    length_desc: SharedString::new_static(
        "दोनों ट्रैक कितनी देर तक साथ बजते हैं। छोटे ट्रैक में फ़ेड भी छोटा होता है।",
    ),
    off: SharedString::new_static("बंद"),
    seconds_unit: SharedString::new_static("से."),
    keep_albums: SharedString::new_static("एल्बम बिना अंतराल के रखें"),
    keep_albums_desc: SharedString::new_static(
        "एक ही एल्बम के लगातार ट्रैक के बीच क्रॉसफ़ेड नहीं होता, ताकि लाइव और कॉन्सेप्ट एल्बम रिकॉर्डिंग जैसे ही बजें।",
    ),
};
