package user

import (
	"fmt"
	"io"
	"regexp"
	"strings"

	types "github.com/Astrak00/AGDownloader/types"

	"github.com/fatih/color"
)

/*
Gets the userID necessary to get the courses
TODO: Change this to a json response
*/
func GetUserInfo(token string) (types.UserInfo, error) {
	url := fmt.Sprintf("https://%s%s?wstoken=%s&wsfunction=core_webservice_get_site_info", types.Domain, types.Webservice, token)
	resp, err := types.HTTPClient.Get(url)
	if err != nil {
		return types.UserInfo{}, types.HideURL(err)
	}
	defer resp.Body.Close()

	body, err := io.ReadAll(resp.Body)
	if err != nil {
		return types.UserInfo{}, err
	}

	if strings.Contains(string(body), "invalidtoken") {
		return types.UserInfo{}, types.ErrInvalidToken
	}

	var userInfo types.UserInfo

	// Find the fullname key and value
	fullName := regexp.MustCompile(`<KEY name="fullname"><VALUE>([^<]+)</VALUE>`)
	maches := fullName.FindStringSubmatch(string(body))
	if len(maches) >= 1 {
		userInfo.FullName = maches[1]
	} else {
		color.Red("Fullname not found\n")
	}

	// Find the userid key and value
	userID := regexp.MustCompile(`<KEY name="userid"><VALUE>([^<]+)</VALUE>`)
	maches = userID.FindStringSubmatch(string(body))
	if len(maches) > 1 {
		userInfo.UserID = maches[1]
	} else {
		color.Red("UserID not found\n")
	}

	return userInfo, nil
}
