import { normalizeLocale } from "./locale-catalog.mjs";
import { surfaceText } from "./surface-i18n.mjs";

// Values from GitHub are never translation keys. These labels are fixed UI copy.
const keys = ["title", "repository", "workflow", "branch", "step", "elapsed", "labels", "unassigned", "assigned", "partial", "stale", "truncated", "hostedHint", "none"];
const terms = {
  en: ["Actions details", "Repository", "Workflow", "Branch", "Current step", "Elapsed", "Labels", "Unassigned", "Assigned", "Partial or unavailable", "Stale", "Detail list limited", "Hosted label hint", "None"],
  ru: ["Детали Actions", "Репозиторий", "Процесс", "Ветка", "Текущий шаг", "Прошло", "Метки", "Не назначен", "Назначен", "Данные неполные или недоступны", "Устарело", "Список деталей ограничен", "Метка раннера GitHub", "Нет"],
  es: ["Detalles de Actions", "Repositorio", "Flujo de trabajo", "Rama", "Paso actual", "Tiempo transcurrido", "Etiquetas", "Sin asignar", "Asignado", "Parcial o no disponible", "Obsoleto", "Lista de detalles limitada", "Indicio de etiqueta alojada", "Ninguno"],
  pt: ["Detalhes de Actions", "Repositório", "Fluxo de trabalho", "Ramo", "Passo atual", "Tempo decorrido", "Etiquetas", "Não atribuído", "Atribuído", "Parcial ou indisponível", "Desatualizado", "Lista de detalhes limitada", "Indício de etiqueta alojada", "Nenhum"],
  de: ["Actions-Details", "Repository", "Workflow", "Branch", "Aktueller Schritt", "Vergangen", "Labels", "Nicht zugewiesen", "Zugewiesen", "Teilweise oder nicht verfügbar", "Veraltet", "Detailliste begrenzt", "Hinweis auf Hosting-Label", "Keine"],
  fr: ["Détails Actions", "Dépôt", "Flux de travail", "Branche", "Étape en cours", "Temps écoulé", "Étiquettes", "Non attribué", "Attribué", "Partiel ou indisponible", "Obsolète", "Liste de détails limitée", "Indice d’étiquette hébergée", "Aucun"],
  it: ["Dettagli Actions", "Repository", "Flusso di lavoro", "Ramo", "Passaggio attuale", "Tempo trascorso", "Etichette", "Non assegnato", "Assegnato", "Parziale o non disponibile", "Obsoleto", "Elenco dettagli limitato", "Indizio di etichetta ospitata", "Nessuno"],
  pl: ["Szczegóły Actions", "Repozytorium", "Przepływ pracy", "Gałąź", "Bieżący krok", "Czas trwania", "Etykiety", "Nieprzypisane", "Przypisane", "Częściowe lub niedostępne", "Nieaktualne", "Ograniczona lista szczegółów", "Wskazówka etykiety hostowanej", "Brak"],
  hi: ["Actions विवरण", "रिपॉज़िटरी", "वर्कफ़्लो", "शाखा", "वर्तमान चरण", "बीता समय", "लेबल", "आवंटित नहीं", "आवंटित", "आंशिक या अनुपलब्ध", "पुराना", "विवरण सूची सीमित", "होस्टेड लेबल का संकेत", "कोई नहीं"],
  "zh-Hant": ["Actions 詳情", "儲存庫", "工作流程", "分支", "目前步驟", "已耗時間", "標籤", "未指派", "已指派", "部分或無法取得", "已過時", "詳細清單有限", "託管標籤提示", "無"],
  ja: ["Actions の詳細", "リポジトリ", "ワークフロー", "ブランチ", "現在のステップ", "経過時間", "ラベル", "未割り当て", "割り当て済み", "一部または取得不可", "古い情報", "詳細リストに上限あり", "ホスト型ラベルのヒント", "なし"],
  nl: ["Actions-details", "Repository", "Werkstroom", "Branch", "Huidige stap", "Verstreken tijd", "Labels", "Niet toegewezen", "Toegewezen", "Gedeeltelijk of niet beschikbaar", "Verouderd", "Detailoverzicht beperkt", "Aanwijzing gehost label", "Geen"],
  sv: ["Actions-detaljer", "Kodförråd", "Arbetsflöde", "Gren", "Aktuellt steg", "Förfluten tid", "Etiketter", "Ej tilldelad", "Tilldelad", "Delvis eller otillgängligt", "Inaktuellt", "Detaljlistan begränsad", "Ledtråd från värdetikett", "Inga"],
  tr: ["Actions ayrıntıları", "Depo", "İş akışı", "Dal", "Geçerli adım", "Geçen süre", "Etiketler", "Atanmamış", "Atanmış", "Kısmi veya kullanılamıyor", "Güncel değil", "Ayrıntı listesi sınırlı", "Barındırılan etiket ipucu", "Yok"],
  ko: ["Actions 상세 정보", "저장소", "워크플로", "브랜치", "현재 단계", "경과 시간", "레이블", "미할당", "할당됨", "일부 또는 사용 불가", "오래된 정보", "상세 목록 제한됨", "호스팅 레이블 단서", "없음"],
  bn: ["Actions বিবরণ", "রিপোজিটরি", "ওয়ার্কফ্লো", "শাখা", "বর্তমান ধাপ", "অতিক্রান্ত সময়", "লেবেল", "অনির্ধারিত", "নির্ধারিত", "আংশিক বা অনুপলব্ধ", "পুরোনো", "বিবরণ তালিকা সীমিত", "হোস্টেড লেবেলের ইঙ্গিত", "কোনোটিই নয়"],
  th: ["รายละเอียด Actions", "ที่เก็บโค้ด", "เวิร์กโฟลว์", "สาขา", "ขั้นตอนปัจจุบัน", "เวลาที่ผ่านไป", "ป้ายกำกับ", "ยังไม่จัดสรร", "จัดสรรแล้ว", "บางส่วนหรือไม่พร้อมใช้งาน", "ข้อมูลเก่า", "รายการรายละเอียดมีขีดจำกัด", "ข้อมูลบ่งชี้จากป้ายกำกับโฮสต์", "ไม่มี"],
  id: ["Detail Actions", "Repositori", "Alur kerja", "Cabang", "Langkah saat ini", "Waktu berlalu", "Label", "Belum ditetapkan", "Ditetapkan", "Sebagian atau tidak tersedia", "Kedaluwarsa", "Daftar detail terbatas", "Petunjuk label terhosting", "Tidak ada"],
  fil: ["Mga detalye ng Actions", "Repository", "Daloy ng trabaho", "Branch", "Kasalukuyang hakbang", "Lumipas na oras", "Mga label", "Hindi nakatalaga", "Nakatalaga", "Bahagya o hindi available", "Luma", "Limitado ang listahan", "Palatandaan ng hosted label", "Wala"],
  ar: ["تفاصيل Actions", "المستودع", "سير العمل", "الفرع", "الخطوة الحالية", "الوقت المنقضي", "التسميات", "غير معين", "معين", "جزئي أو غير متاح", "قديم", "قائمة التفاصيل محدودة", "إشارة تسمية مضيفة", "لا شيء"]
};
export function detailText(locale, key) {
  const index = keys.indexOf(key);
  return index < 0 ? surfaceText(locale, key) : terms[normalizeLocale(locale)][index];
}
export const detailTranslationKeys = Object.freeze([...keys]);
