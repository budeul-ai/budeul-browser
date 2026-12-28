"""Fixed opt-in public tasks. Keep place names, IDs, order and prices out of the cases."""

from dataclasses import dataclass


@dataclass(frozen=True)
class MapCase:
    key: str
    query: str
    category: str
    station: str
    group: str


# The first four form a 2 x 2 comparison. The last three are held back
# until the implementation and the scoring rules have been frozen.
CASES = (
    MapCase("jeongja-ramen", "정자역 라멘", "일본식라면", "정자역 신분당선", "reference"),
    MapCase("seongsu-coffee", "성수역 카페", "카페,디저트", "성수역 2호선", "crossed"),
    MapCase("seongsu-ramen", "성수역 라멘", "일본식라면", "성수역 2호선", "area"),
    MapCase("jeongja-coffee", "정자역 카페", "카페,디저트", "정자역 신분당선", "category"),
    MapCase("suwon-cutlet", "수원역 돈가스", "돈가스", "수원역 1호선", "crossed"),
    MapCase("hongik-pizza", "홍대입구역 피자", "피자", "홍대입구역 2호선", "crossed"),
    MapCase("seomyeon-soup", "서면역 국밥", "국밥", "서면역 부산1호선", "crossed"),
    MapCase("daejeon-bakery", "대전 시청역 빵집", "베이커리", "시청역 대전1호선", "crossed"),
    MapCase("pangyo-ramen", "판교역 라멘", "일본식라면", "판교역 신분당선", "holdout"),
    MapCase("jamsil-sushi", "잠실역 초밥", "초밥,롤", "잠실역 2호선", "holdout"),
    MapCase("jeonpo-coffee", "전포역 카페", "카페,디저트", "전포역 부산2호선", "holdout"),
)

BY_KEY = {case.key: case for case in CASES}
BY_QUERY = {case.query: case for case in CASES}
